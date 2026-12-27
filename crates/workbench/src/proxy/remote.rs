use std::{
    io::BufReader,
    path::Path,
    process::{Command, Output, Stdio},
};

use anyhow::{Context, Result, anyhow};
use flate2::read::GzDecoder;
use language::{
    directory::Directory,
    meta::{self, ReleaseType},
};
use rpc::{
    RpcMessage,
    core::CoreRpcHandler,
    proxy::{ProxyRpc, ProxyRpcHandler},
    stdio_transport,
};
use thiserror::Error;
use tracing::debug;

const UNIX_PROXY_SCRIPT: &[u8] = include_bytes!("../../../../extra/proxy.sh");

#[derive(Clone, Copy, Error, Debug, PartialEq, Eq, strum_macros::Display)]
#[strum(ascii_case_insensitive)]
enum HostPlatform {
    UnknownOS,
    #[strum(serialize = "linux")]
    Linux,
    #[strum(serialize = "darwin")]
    Darwin,
    #[strum(serialize = "bsd")]
    Bsd,
}

/// serialise via strum to arch name that is used
/// in CI artefacts
#[derive(Clone, Copy, Error, Debug, PartialEq, Eq, strum_macros::Display)]
#[strum(ascii_case_insensitive)]
enum HostArchitecture {
    UnknownArch,
    #[strum(serialize = "x86_64")]
    AMD64,
    #[strum(serialize = "x86")]
    X86,
    #[strum(serialize = "aarch64")]
    ARM64,
    #[strum(serialize = "armv7")]
    ARM32v7,
    #[strum(serialize = "armhf")]
    ARM32v6,
}

pub trait Remote: Sized {
    #[allow(unused)]
    fn home_dir(&self) -> Result<String> {
        let cmd = self
            .command_builder()
            .arg("echo")
            .arg("-n")
            .arg("$HOME")
            .stdout(Stdio::piped())
            .output()?;

        Ok(String::from_utf8(cmd.stdout)?)
    }

    fn upload_file(&self, local: impl AsRef<Path>, remote: &str) -> Result<()>;

    fn command_builder(&self) -> Command;
}

/// An error with what a command wrote if it failed. `what` names what it was to do.
pub(super) fn check(output: &Output, what: &str) -> Result<()> {
    if output.status.success() {
        return Ok(());
    }
    Err(anyhow!(
        "{what} failed ({}): {}",
        output.status,
        String::from_utf8_lossy(&output.stderr).trim_end()
    ))
}

pub(crate) fn start_remote(
    remote: impl Remote,
    core_rpc: CoreRpcHandler,
    proxy_rpc: ProxyRpcHandler,
) -> Result<()> {
    // Unix-like systems due to POSIX, always have /bin/sh which should not
    // be necessary to use explicitly most of the time, as many wide-spread
    // shells retain similar syntax, although shells like Nushell might not
    // work (hopefully no one uses it as login shell)
    use HostPlatform::*;
    let (platform, architecture) = host_specification(&remote)?;

    if platform == UnknownOS || architecture == HostArchitecture::UnknownArch {
        return Err(anyhow!(
            "Unknown OS and/or architecture: {platform}/{architecture}"
        ));
    }

    // ! Below paths have to be synced with what is
    // ! returned by Config::proxy_directory()
    let remote_proxy_path = match platform {
        Darwin => format!(
            "~/Library/Application\\ Support/dev.aigent.{}/proxy",
            meta::NAME
        ),
        _ => {
            format!("~/.local/share/{}/proxy", meta::NAME.to_lowercase())
        }
    };

    // The proxy is the one Lapce releases: Aigent has no releases of its own yet.
    let remote_proxy_file = format!("{remote_proxy_path}/lapce");

    if !remote
        .command_builder()
        .args([&remote_proxy_file, "--version"])
        .output()
        .map(|output| {
            if meta::RELEASE == ReleaseType::Debug {
                String::from_utf8_lossy(&output.stdout).starts_with("Lapce-proxy")
            } else {
                String::from_utf8_lossy(&output.stdout).trim()
                    == format!("Lapce-proxy {}", meta::VERSION)
            }
        })
        .unwrap_or_else(|err| {
            tracing::warn!(
                "the version of the remote proxy could not be asked, it is \
                 installed again: {err}"
            );
            false
        })
    {
        download_remote(
            &remote,
            &platform,
            &architecture,
            &remote_proxy_path,
            &remote_proxy_file,
        )?;
    };

    debug!("remote proxy path: {remote_proxy_path}");

    let mut child = remote
        .command_builder()
        .arg(&remote_proxy_file)
        .arg("--proxy")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()?;
    let stdin = child
        .stdin
        .take()
        .ok_or_else(|| anyhow!("can't find stdin"))?;
    let stdout = BufReader::new(
        child
            .stdout
            .take()
            .ok_or_else(|| anyhow!("can't find stdout"))?,
    );
    debug!("process id: {}", child.id());

    let (writer_tx, writer_rx) = crossbeam_channel::unbounded();
    let (reader_tx, reader_rx) = crossbeam_channel::unbounded();
    stdio_transport(stdin, writer_rx, stdout, reader_tx);

    let local_proxy_rpc = proxy_rpc.clone();
    let local_writer_tx = writer_tx.clone();
    std::thread::Builder::new()
        .name("ProxyRpcHandler".to_owned())
        .spawn(move || {
            for msg in local_proxy_rpc.rx() {
                match msg {
                    ProxyRpc::Request(id, rpc) => {
                        if local_writer_tx.send(RpcMessage::Request(id, rpc)).is_err()
                        {
                            log_remote_gone("a request to the remote proxy");
                        }
                    }
                    ProxyRpc::Notification(rpc) => {
                        if local_writer_tx
                            .send(RpcMessage::Notification(rpc))
                            .is_err()
                        {
                            log_remote_gone("a notification to the remote proxy");
                        }
                    }
                    ProxyRpc::Shutdown => {
                        if let Err(err) = child.kill() {
                            tracing::warn!(
                                "the ssh of the remote proxy could not be ended: {err}"
                            );
                        }
                        if let Err(err) = child.wait() {
                            tracing::warn!(
                                "waiting for the ssh of the remote proxy to end \
                                 failed: {err}"
                            );
                        }
                        return;
                    }
                }
            }
        })
        .unwrap();

    for msg in reader_rx {
        match msg {
            RpcMessage::Request(id, req) => {
                let writer_tx = writer_tx.clone();
                let core_rpc = core_rpc.clone();
                std::thread::spawn(move || {
                    let answer = match core_rpc.request(req) {
                        Ok(resp) => RpcMessage::Response(id, resp),
                        Err(err) => RpcMessage::Error(id, err),
                    };
                    if writer_tx.send(answer).is_err() {
                        log_remote_gone("an answer to the remote proxy");
                    }
                });
            }
            RpcMessage::Notification(n) => {
                core_rpc.notification(n);
            }
            RpcMessage::Response(id, resp) => {
                proxy_rpc.handle_response(id, Ok(resp));
            }
            RpcMessage::Error(id, err) => {
                proxy_rpc.handle_response(id, Err(err));
            }
        }
    }

    Ok(())
}

/// The writing thread logs why it ended.
fn log_remote_gone(what: &str) {
    tracing::debug!("{what} is dropped, the connection to it has ended");
}

fn download_remote(
    remote: &impl Remote,
    platform: &HostPlatform,
    architecture: &HostArchitecture,
    remote_proxy_path: &str,
    remote_proxy_file: &str,
) -> Result<()> {
    use base64::{Engine as _, engine::general_purpose};

    let proxy_script = general_purpose::STANDARD.encode(UNIX_PROXY_SCRIPT);

    let version = match meta::RELEASE {
        ReleaseType::Debug => "nightly".to_string(),
        ReleaseType::Nightly => "nightly".to_string(),
        ReleaseType::Stable => format!("v{}", meta::VERSION),
    };
    let cmd = remote
        .command_builder()
        .args([
            "echo",
            &proxy_script,
            "|",
            "base64",
            "-d",
            "|",
            "sh",
            "/dev/stdin",
            &version,
            remote_proxy_path,
        ])
        .output()?;

    debug!("{}", String::from_utf8_lossy(&cmd.stderr));
    debug!("{}", String::from_utf8_lossy(&cmd.stdout));

    if !cmd.status.success() {
        tracing::warn!(
            "the remote host could not download the proxy itself ({}), it is \
             downloaded here if it is not there",
            cmd.status
        );
        let cmd = remote
            .command_builder()
            .arg("test")
            .arg("-e")
            .arg(remote_proxy_file)
            .status()?;
        if !cmd.success() {
            let proxy_filename = format!("lapce-proxy-{platform}-{architecture}");
            let local_proxy_file = Directory::proxy_directory()
                .ok_or_else(|| anyhow!("can't find proxy directory"))?
                .join(&proxy_filename);
            // remove possibly outdated proxy
            if local_proxy_file.exists() {
                // TODO: add proper proxy version detection and update proxy
                // when needed
                std::fs::remove_file(&local_proxy_file)?;
            }
            let proxy_version = match meta::RELEASE {
                meta::ReleaseType::Stable => meta::VERSION,
                _ => "nightly",
            };
            let url = format!(
                "https://github.com/lapce/lapce/releases/download/{proxy_version}/{proxy_filename}.gz"
            );
            debug!("proxy download URI: {url}");
            let mut resp = proxy::get_url(url, None)
                .context("the proxy for the remote host could not be downloaded")?;
            if !resp.status().is_success() {
                return Err(anyhow!(
                    "the proxy for the remote host could not be downloaded: {}",
                    resp.status()
                ));
            }
            let mut out =
                std::fs::File::create(&local_proxy_file).with_context(|| {
                    format!("{local_proxy_file:?} could not be created")
                })?;
            let mut gz = GzDecoder::new(&mut resp);
            std::io::copy(&mut gz, &mut out)
                .context("the downloaded proxy could not be unpacked")?;

            let output = remote
                .command_builder()
                .arg("mkdir")
                .arg("-p")
                .arg(remote_proxy_path)
                .output()?;
            check(&output, "making the folder of the proxy on the remote host")?;

            remote.upload_file(&local_proxy_file, remote_proxy_file)?;
            let output = remote
                .command_builder()
                .arg("chmod")
                .arg("+x")
                .arg(remote_proxy_file)
                .output()?;
            check(&output, "making the proxy on the remote host executable")?;
        }
    }

    Ok(())
}

fn host_specification(
    remote: &impl Remote,
) -> Result<(HostPlatform, HostArchitecture)> {
    use HostArchitecture::*;
    use HostPlatform::*;

    let cmd = remote
        .command_builder()
        .args(["uname", "-sm"])
        .output()
        .context("ssh did not start")?;
    check(&cmd, "asking the remote host for its system")?;

    let stdout = String::from_utf8_lossy(&cmd.stdout).to_lowercase();
    let stdout = stdout.trim();
    debug!("the remote host is {stdout:?}");
    Ok(match stdout.split_once(' ') {
        Some((os, arch)) => (parse_os(os), parse_arch(arch)),
        None => (UnknownOS, UnknownArch),
    })
}

fn parse_arch(arch: &str) -> HostArchitecture {
    use HostArchitecture::*;
    // processor architectures be like that
    match arch {
        "amd64" | "x64" | "x86_64" => AMD64,
        "x86" | "i386" | "i586" | "i686" => X86,
        "arm" | "armhf" | "armv6" => ARM32v6,
        "armv7" | "armv7l" => ARM32v7,
        "arm64" | "armv8" | "aarch64" => ARM64,
        _ => UnknownArch,
    }
}

fn parse_os(os: &str) -> HostPlatform {
    use HostPlatform::*;
    match os {
        "linux" => Linux,
        "darwin" => Darwin,
        v if v.ends_with("bsd") => Bsd,
        _ => UnknownOS,
    }
}
