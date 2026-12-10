use std::{
    fs::{self, File, OpenOptions, TryLockError},
    io::{self, Write as _},
    path::PathBuf,
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncBufReadExt as _, AsyncReadExt as _, BufReader},
    runtime::Handle,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InstanceCommand {
    Show,
    Translate,
    Background,
}

impl InstanceCommand {
    pub fn from_args() -> (Self, bool) {
        let args: Vec<_> = std::env::args_os().skip(1).collect();
        let start_background = args
            .iter()
            .any(|arg| arg == "--background" || arg == "--minimized");
        let command = if args
            .iter()
            .any(|arg| arg == "--translate" || arg == "--aktar" || arg == "-t")
        {
            Self::Translate
        } else if start_background {
            Self::Background
        } else {
            Self::Show
        };
        (command, start_background)
    }

    fn as_wire(self) -> &'static [u8] {
        match self {
            Self::Show => b"SHOW\n",
            Self::Translate => b"TRANSLATE\n",
            Self::Background => b"BACKGROUND\n",
        }
    }
}

pub struct Instance {
    _lock: File,
    #[cfg(unix)]
    socket: Option<PathBuf>,
    endpoint: PathBuf,
}

impl Instance {
    pub fn claim(command: InstanceCommand) -> anyhow::Result<Option<Self>> {
        let dir = crate::account::config_dir()
            .ok_or_else(|| io::Error::other("No user configuration directory."))?;
        fs::create_dir_all(&dir)?;
        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(dir.join("instance.lock"))?;
        let endpoint = endpoint(&dir);
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            if send(&endpoint, command).is_ok() {
                return Ok(None);
            }
            match lock.try_lock() {
                Ok(()) => {
                    return Ok(Some(Self {
                        _lock: lock,
                        #[cfg(unix)]
                        socket: None,
                        endpoint,
                    }));
                }
                Err(TryLockError::WouldBlock) if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(25));
                }
                Err(TryLockError::WouldBlock) => {
                    anyhow::bail!(
                        "DeepL Basic is starting or its command listener is unavailable."
                    );
                }
                Err(err) => return Err(err.into()),
            }
        }
    }

    pub fn listen(
        &mut self,
        runtime: &Handle,
        on_command: impl Fn(InstanceCommand) + Send + 'static,
    ) -> io::Result<()> {
        let _enter = runtime.enter();

        #[cfg(unix)]
        {
            use std::os::unix::fs::FileTypeExt as _;

            match fs::symlink_metadata(&self.endpoint) {
                Ok(meta) if meta.file_type().is_socket() => fs::remove_file(&self.endpoint)?,
                Ok(_) => return Err(io::Error::other("The instance socket path is occupied.")),
                Err(err) if err.kind() == io::ErrorKind::NotFound => {}
                Err(err) => return Err(err),
            }
            let listener = tokio::net::UnixListener::bind(&self.endpoint)?;
            self.socket = Some(self.endpoint.clone());
            runtime.spawn(async move {
                while let Ok((stream, _)) = listener.accept().await {
                    if let Some(command) = read_command(stream).await {
                        on_command(command);
                    }
                }
            });
        }

        #[cfg(windows)]
        {
            use tokio::net::windows::named_pipe::ServerOptions;

            let mut pipe = ServerOptions::new()
                .first_pipe_instance(true)
                .access_outbound(false)
                .create(&self.endpoint)?;
            runtime.spawn(async move {
                while pipe.connect().await.is_ok() {
                    if let Some(command) = read_command(&mut pipe).await {
                        on_command(command);
                    }
                    if pipe.disconnect().is_err() {
                        break;
                    }
                }
            });
        }

        Ok(())
    }
}

#[cfg(unix)]
impl Drop for Instance {
    fn drop(&mut self) {
        if let Some(socket) = &self.socket {
            let _ = fs::remove_file(socket);
        }
    }
}

async fn read_command(stream: impl tokio::io::AsyncRead + Unpin) -> Option<InstanceCommand> {
    let mut bytes = Vec::with_capacity(11);
    let mut reader = BufReader::with_capacity(11, stream).take(11);
    tokio::time::timeout(
        Duration::from_millis(500),
        reader.read_until(b'\n', &mut bytes),
    )
    .await
    .ok()?
    .ok()?;
    match bytes.as_slice() {
        b"SHOW\n" => Some(InstanceCommand::Show),
        b"TRANSLATE\n" => Some(InstanceCommand::Translate),
        b"BACKGROUND\n" => Some(InstanceCommand::Background),
        _ => None,
    }
}

#[cfg(unix)]
fn send(endpoint: &std::path::Path, command: InstanceCommand) -> io::Result<()> {
    std::os::unix::net::UnixStream::connect(endpoint)?.write_all(command.as_wire())
}

#[cfg(windows)]
fn send(endpoint: &std::path::Path, command: InstanceCommand) -> io::Result<()> {
    OpenOptions::new()
        .write(true)
        .open(endpoint)?
        .write_all(command.as_wire())
}

#[cfg(target_os = "linux")]
fn endpoint(_dir: &std::path::Path) -> PathBuf {
    if let Some(runtime_dir) = std::env::var_os("XDG_RUNTIME_DIR").filter(|v| !v.is_empty()) {
        return PathBuf::from(runtime_dir).join("deepl-basic.sock");
    }
    let uid = rustix::process::getuid().as_raw();
    std::env::temp_dir().join(format!("deepl-basic-{uid}.sock"))
}

#[cfg(target_os = "macos")]
fn endpoint(_dir: &std::path::Path) -> PathBuf {
    std::env::temp_dir().join("deepl-basic.sock")
}

#[cfg(windows)]
fn endpoint(dir: &std::path::Path) -> PathBuf {
    use std::hash::{DefaultHasher, Hash as _, Hasher as _};

    let mut hash = DefaultHasher::new();
    dir.hash(&mut hash);
    PathBuf::from(format!(r"\\.\pipe\deepl-basic-{:016x}", hash.finish()))
}
