#![allow(clippy::manual_clamp)]

pub mod agent;
pub mod cli;
pub mod dispatch;
#[cfg(test)]
mod plugin_catalog_tests;
mod quiet_paths;
pub mod watcher;

use std::{
    io::{BufReader, stdin, stdout},
    process::exit,
    sync::Arc,
    thread,
};

use anyhow::{Result, anyhow};
use clap::Parser;
use dispatch::Dispatcher;
// Kept for the crates that still name these by their old paths. To be removed once they name
// the crates themselves.
pub use http_client::{Offline, get_url, log_network_error, set_offline};
use paths::Directory;
pub use plugin_host as plugin;
pub use pty as terminal;
use rpc::{
    RpcMessage,
    core::{CoreRpc, CoreRpcHandler},
    file::PathObject,
    proxy::{ProxyMessage, ProxyNotification, ProxyRpcHandler},
    stdio::stdio_transport,
};
use tracing::error;

#[derive(Parser)]
// Lapce asks a remote host's proxy for this name, and so does Aigent, which runs Lapce's there.
#[clap(name = "Lapce-proxy")]
#[clap(version = meta::VERSION)]
struct Cli {
    #[clap(short, long, action, hide = true)]
    proxy: bool,

    /// Paths to file(s) and/or folder(s) to open.
    /// When path is a file (that exists or not),
    /// it accepts `path:line:column` syntax
    /// to specify line and column at which it should open the file
    #[clap(value_parser = cli::parse_file_line_column)]
    #[clap(value_hint = clap::ValueHint::AnyPath)]
    paths: Vec<PathObject>,
}

pub fn mainloop() {
    let cli = Cli::parse();
    if !cli.proxy {
        if let Err(e) = cli::try_open_in_existing_process(&cli.paths) {
            error!("failed to open path(s): {e}");
        };
        exit(1);
    }
    let core_rpc = CoreRpcHandler::new();
    let proxy_rpc = ProxyRpcHandler::new();
    let mut dispatcher = Dispatcher::new(core_rpc.clone(), proxy_rpc.clone());

    let (writer_tx, writer_rx) = crossbeam_channel::unbounded();
    let (reader_tx, reader_rx) = crossbeam_channel::unbounded();
    stdio_transport(stdout(), writer_rx, BufReader::new(stdin()), reader_tx);

    let local_core_rpc = core_rpc.clone();
    let local_writer_tx = writer_tx.clone();
    thread::spawn(move || {
        for msg in local_core_rpc.rx() {
            match msg {
                CoreRpc::Request(id, rpc) => {
                    if let Err(err) =
                        local_writer_tx.send(RpcMessage::Request(id, rpc))
                    {
                        tracing::error!("{:?}", err);
                    }
                }
                CoreRpc::Notification(rpc) => {
                    if let Err(err) =
                        local_writer_tx.send(RpcMessage::Notification(rpc))
                    {
                        tracing::error!("{:?}", err);
                    }
                }
                CoreRpc::Shutdown => {
                    return;
                }
            }
        }
    });

    let local_proxy_rpc = proxy_rpc.clone();
    let writer_tx = Arc::new(writer_tx);
    thread::spawn(move || {
        for msg in reader_rx {
            match msg {
                RpcMessage::Request(id, req) => {
                    let writer_tx = writer_tx.clone();
                    local_proxy_rpc.request_async(req, move |result| match result {
                        Ok(resp) => {
                            if let Err(err) =
                                writer_tx.send(RpcMessage::Response(id, resp))
                            {
                                tracing::error!("{:?}", err);
                            }
                        }
                        Err(e) => {
                            if let Err(err) =
                                writer_tx.send(RpcMessage::Error(id, e))
                            {
                                tracing::error!("{:?}", err);
                            }
                        }
                    });
                }
                RpcMessage::Notification(n) => {
                    local_proxy_rpc.notification(n);
                }
                RpcMessage::Response(id, resp) => {
                    core_rpc.handle_response(id, Ok(resp));
                }
                RpcMessage::Error(id, err) => {
                    core_rpc.handle_response(id, Err(err));
                }
            }
        }
        local_proxy_rpc.shutdown();
    });

    let local_proxy_rpc = proxy_rpc.clone();
    std::thread::spawn(move || {
        if let Err(err) = listen_local_socket(local_proxy_rpc) {
            tracing::warn!(
                "listening on the local socket failed, paths given to another \
                 lapce are not opened here: {err:#}"
            );
        }
    });
    if let Err(err) = register_lapce_path() {
        tracing::warn!("the folder of lapce could not be added to PATH: {err:#}");
    }

    proxy_rpc.mainloop(&mut dispatcher);
}

pub fn register_lapce_path() -> Result<()> {
    let exedir = std::env::current_exe()?
        .parent()
        .ok_or(anyhow!("can't get parent dir of exe"))?
        .canonicalize()?;

    let current_path = std::env::var("PATH")?;
    let paths = std::env::split_paths(&current_path);
    for path in paths {
        // An entry of PATH that is not there, as many are, is not the folder of lapce.
        if path.canonicalize().is_ok_and(|path| path == exedir) {
            return Ok(());
        }
    }
    let paths = std::env::split_paths(&current_path);
    let paths = std::env::join_paths(std::iter::once(exedir).chain(paths))?;

    unsafe {
        std::env::set_var("PATH", paths);
    }

    Ok(())
}

fn listen_local_socket(proxy_rpc: ProxyRpcHandler) -> Result<()> {
    let local_socket = Directory::local_socket()
        .ok_or_else(|| anyhow!("can't get local socket folder"))?;
    match std::fs::remove_file(&local_socket) {
        Ok(()) => {}
        // No lapce before this one has left its socket.
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => {
            tracing::warn!(
                "the local socket {local_socket:?} of a lapce before could not \
                 be removed: {err:#}"
            );
        }
    }
    let socket =
        interprocess::local_socket::LocalSocketListener::bind(local_socket)?;
    for stream in socket.incoming() {
        let stream = match stream {
            Ok(stream) => stream,
            Err(err) => {
                tracing::warn!(
                    "a connection to the local socket was not accepted: {err:#}"
                );
                continue;
            }
        };
        let mut reader = BufReader::new(stream);
        let proxy_rpc = proxy_rpc.clone();
        thread::spawn(move || {
            loop {
                let msg: Option<ProxyMessage> =
                    match rpc::stdio::read_msg(&mut reader) {
                        Ok(msg) => msg,
                        // The other lapce has said what it had to say.
                        Err(err)
                            if err.kind() == std::io::ErrorKind::UnexpectedEof =>
                        {
                            tracing::debug!(
                                "a connection to the local socket closed: {err}"
                            );
                            return;
                        }
                        Err(err) => {
                            tracing::warn!(
                                "reading from a connection to the local socket \
                                 failed: {err:#}"
                            );
                            return;
                        }
                    };
                if let Some(RpcMessage::Notification(
                    ProxyNotification::OpenPaths { paths },
                )) = msg
                {
                    proxy_rpc.notification(ProxyNotification::OpenPaths { paths });
                }
            }
        });
    }
    Ok(())
}
