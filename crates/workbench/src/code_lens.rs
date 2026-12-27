use std::rc::Rc;

use rpc::dap_types::{ConfigSource, RunDebugConfig};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use command::InternalCommand;
use common::CommonData;
use debugger::RunDebugMode;

#[derive(Serialize, Deserialize)]
struct CargoArgs {
    #[serde(rename = "cargoArgs")]
    pub cargo_args: Vec<String>,

    #[serde(rename = "cargoExtraArgs")]
    pub cargo_extra_args: Vec<String>,

    #[serde(rename = "executableArgs")]
    pub executable_args: Vec<String>,
}

#[derive(Serialize, Deserialize)]
struct RustArgs {
    pub args: CargoArgs,
    pub kind: String,
    pub label: String,
    pub location: lsp_types::LocationLink,
}

#[derive(Clone)]
pub struct CodeLensData {
    common: Rc<CommonData>,
}

impl CodeLensData {
    pub fn new(common: Rc<CommonData>) -> Self {
        Self { common }
    }

    pub fn run(&self, command: &str, args: Vec<Value>) {
        match command {
            "rust-analyzer.runSingle" | "rust-analyzer.debugSingle" => {
                let mode = if command == "rust-analyzer.runSingle" {
                    RunDebugMode::Run
                } else {
                    RunDebugMode::Debug
                };
                if let Some(config) = self.get_rust_command_config(&args, mode) {
                    self.common
                        .internal_command
                        .send(InternalCommand::RunAndDebug { mode, config });
                }
            }
            _ => {
                tracing::warn!(
                    "the command {command:?} of a language server is not supported \
                     and is not run"
                );
            }
        }
    }

    fn get_rust_command_config(
        &self,
        args: &[Value],
        mode: RunDebugMode,
    ) -> Option<RunDebugConfig> {
        if let Some(args) = args.first() {
            let mut cargo_args = match serde_json::from_value::<RustArgs>(
                args.clone(),
            ) {
                Ok(args) => args,
                Err(err) => {
                    tracing::warn!(
                        "what rust-analyzer gives to run is not understood and is \
                         not run: {err}"
                    );
                    return None;
                }
            };
            cargo_args
                .args
                .cargo_args
                .extend(cargo_args.args.cargo_extra_args);
            if !cargo_args.args.executable_args.is_empty() {
                cargo_args.args.cargo_args.push("--".to_string());
                cargo_args
                    .args
                    .cargo_args
                    .extend(cargo_args.args.executable_args);
            }
            Some(RunDebugConfig {
                ty: None,
                name: cargo_args.label,
                program: cargo_args.kind,
                args: Some(cargo_args.args.cargo_args),
                cwd: None,
                env: None,
                prelaunch: None,
                debug_command: None,
                dap_id: Default::default(),
                tracing_output: mode == RunDebugMode::Debug,
                config_source: ConfigSource::CodeLens,
            })
        } else {
            tracing::warn!("rust-analyzer gave nothing to run");
            None
        }
    }
}
