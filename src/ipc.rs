use std::{path::PathBuf, sync::Arc};

/// Commands sent from secondary CLI invocations to the running background instance.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InstanceCommand {
    Show,
    Translate,
}

impl InstanceCommand {
    pub fn from_args() -> Self {
        if std::env::args().any(|a| matches!(a.as_str(), "--translate" | "--aktar" | "-t")) {
            Self::Translate
        } else {
            Self::Show
        }
    }

    fn as_wire(self) -> &'static [u8] {
        match self {
            Self::Show => b"SHOW\n",
            Self::Translate => b"TRANSLATE\n",
        }
    }

    fn from_wire(line: &str) -> Self {
        match line.trim() {
            "TRANSLATE" => Self::Translate,
            _ => Self::Show,
        }
    }
}

/// Attempts to forward a command to an already-running instance.
/// Returns `true` if another instance received the command (so this process should exit).
pub fn notify_existing_instance(cmd: InstanceCommand) -> bool {
    #[cfg(target_os = "linux")]
    {
        use std::io::Write as _;
        use std::os::unix::net::UnixStream;
        let Some(path) = socket_path() else {
            return false;
        };
        if let Ok(mut stream) = UnixStream::connect(&path) {
            let _ = stream.write_all(cmd.as_wire());
            let _ = stream.flush();
            return true;
        }
    }
    #[cfg(not(target_os = "linux"))]
    let _ = cmd;
    false
}

/// Starts the single-instance Unix socket server on the Tokio runtime.
pub fn spawn_server(
    runtime: &tokio::runtime::Handle,
    on_command: Arc<dyn Fn(InstanceCommand) + Send + Sync>,
) {
    #[cfg(target_os = "linux")]
    {
        use tokio::io::{AsyncBufReadExt as _, BufReader};
        use tokio::net::UnixListener;

        let Some(path) = socket_path() else {
            return;
        };
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let _ = std::fs::remove_file(&path);
        let _enter = runtime.enter();
        let Ok(listener) = UnixListener::bind(&path) else {
            return;
        };
        runtime.spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let mut line = String::new();
                let mut reader = BufReader::new(stream);
                if reader.read_line(&mut line).await.is_ok() {
                    on_command(InstanceCommand::from_wire(&line));
                }
            }
        });
    }
    #[cfg(not(target_os = "linux"))]
    let _ = (runtime, on_command);
}

pub fn cleanup_socket() {
    #[cfg(target_os = "linux")]
    if let Some(path) = socket_path() {
        let _ = std::fs::remove_file(path);
    }
}

#[cfg(target_os = "linux")]
fn socket_path() -> Option<PathBuf> {
    if let Some(runtime_dir) = std::env::var_os("XDG_RUNTIME_DIR").filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(runtime_dir).join("deepl-basic.sock"));
    }
    let uid = rustix::process::getuid().as_raw();
    Some(std::env::temp_dir().join(format!("deepl-basic-{uid}.sock")))
}
