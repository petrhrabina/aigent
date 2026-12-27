use std::{path::Path, process::Command};

use anyhow::{Context, Result};
use tracing::debug;

use super::remote::{Remote, check};
use crate::proxy::new_command;
use app_types::workspace::SshHost;

pub struct SshRemote {
    pub ssh: SshHost,
}

impl SshRemote {
    const SSH_ARGS: &'static [&'static str] = &[
        "-o",
        "ControlMaster=auto",
        "-o",
        "ControlPath=~/.ssh/cm_%C",
        "-o",
        "ControlPersist=30m",
        "-o",
        "ConnectTimeout=15",
    ];
}

impl Remote for SshRemote {
    fn upload_file(&self, local: impl AsRef<Path>, remote: &str) -> Result<()> {
        let mut cmd = new_command("scp");

        cmd.args(Self::SSH_ARGS);

        if let Some(port) = self.ssh.port {
            cmd.arg("-P").arg(port.to_string());
        }

        let output = cmd
            .arg(local.as_ref())
            .arg(format!("{}:{remote}", self.ssh.user_host()))
            .output()
            .context("scp did not start")?;

        debug!("scp: {}", String::from_utf8_lossy(&output.stdout));
        check(&output, "copying the proxy to the remote host with scp")
    }

    fn command_builder(&self) -> Command {
        let mut cmd = new_command("ssh");
        cmd.args(Self::SSH_ARGS);

        if let Some(port) = self.ssh.port {
            cmd.arg("-p").arg(port.to_string());
        }

        cmd.arg(self.ssh.user_host());

        if std::env::var_os("LAPCE_DEBUG").is_some_and(|debug| !debug.is_empty()) {
            cmd.arg("-v");
        }

        cmd
    }
}
