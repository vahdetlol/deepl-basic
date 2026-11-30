use anyhow::{Context, Result, anyhow, bail, ensure};
use rmcp::transport::auth::{
    AuthClient, AuthError, AuthorizationManager, AuthorizationRequest, AuthorizationSession,
    CredentialRefreshGuard, CredentialStore, StoredCredentials,
};
use std::{fs, io, path::PathBuf, sync::OnceLock, time::Duration};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::{TcpListener, TcpStream},
    time::timeout,
};
use url::Url;

pub const SERVER: &str = "https://mcp.deepl.com/v1/mcp";
pub type Client = AuthClient<reqwest::Client>;

#[derive(Clone)]
pub struct SessionFile(PathBuf);

pub fn config_dir() -> Option<PathBuf> {
    let legacy = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|v| PathBuf::from(v).join(".config")))
        .map(|dir| dir.join("deepl-basic"));

    #[cfg(target_os = "linux")]
    let native = std::env::home_dir().map(|home| home.join(".config"));
    #[cfg(target_os = "macos")]
    let native = std::env::home_dir().map(|home| home.join("Library/Application Support"));
    #[cfg(windows)]
    let native = std::env::var_os("APPDATA")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from);

    let native = native.map(|dir| dir.join("deepl-basic"));
    #[cfg(not(target_os = "linux"))]
    if native.as_ref().is_some_and(|dir| dir.is_dir()) {
        return native;
    }

    #[cfg(target_os = "linux")]
    return legacy.or(native);
    #[cfg(not(target_os = "linux"))]
    legacy.filter(|dir| dir.is_dir()).or(native)
}

impl SessionFile {
    pub fn location() -> Option<Self> {
        Some(Self(config_dir()?.join("session.json")))
    }

    pub fn exists(&self) -> bool {
        self.0.is_file()
    }

    fn lock_file(&self) -> io::Result<fs::File> {
        let dir = self.0.parent().unwrap();
        fs::create_dir_all(dir)?;
        fs::File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(self.0.with_extension("lock"))
    }

    pub fn forget(&self) -> io::Result<()> {
        if !self.exists() {
            return Ok(());
        }
        let lock = self.lock_file()?;
        lock.try_lock()?;
        self.remove()
    }

    fn remove(&self) -> io::Result<()> {
        match fs::remove_file(&self.0) {
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
            other => other,
        }
    }

    fn read(&self) -> Result<Option<StoredCredentials>, AuthError> {
        match fs::read(&self.0) {
            Ok(data) => serde_json::from_slice(&data).map(Some).map_err(store_error),
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(err) => Err(store_error(err)),
        }
    }
}

fn store_error(err: impl std::fmt::Display) -> AuthError {
    AuthError::CredentialStoreError(err.to_string())
}

// A newly registered OAuth client belongs to one sign-in. If a second window
// signs in with another account, the first window must never read its token.
struct SessionStore {
    file: SessionFile,
    client_id: OnceLock<String>,
}

impl SessionStore {
    fn new(file: SessionFile) -> Self {
        Self {
            file,
            client_id: OnceLock::new(),
        }
    }
}

#[async_trait::async_trait]
impl CredentialStore for SessionStore {
    async fn load(&self) -> Result<Option<StoredCredentials>, AuthError> {
        let stored = self.file.read()?;
        if let Some(credentials) = &stored {
            let bound = self.client_id.get_or_init(|| credentials.client_id.clone());
            if *bound != credentials.client_id {
                return Err(AuthError::AuthorizationRequired);
            }
        }
        Ok(stored)
    }

    async fn save(&self, credentials: StoredCredentials) -> Result<(), AuthError> {
        // Refresh already holds the inter-process lock. Acquire it separately for a new login.
        let _guard = if self.client_id.get().is_none() {
            self.acquire_refresh_guard().await?
        } else {
            None
        };
        let bound = self.client_id.get_or_init(|| credentials.client_id.clone());
        if *bound != credentials.client_id {
            return Err(AuthError::AuthorizationRequired);
        }
        let dir = self.file.0.parent().unwrap();
        let mut tmp = tempfile::NamedTempFile::new_in(dir).map_err(store_error)?;
        serde_json::to_writer(&mut tmp, &credentials).map_err(store_error)?;
        tmp.persist(&self.file.0).map_err(store_error)?;
        Ok(())
    }

    async fn clear(&self) -> Result<(), AuthError> {
        let _guard = self.acquire_refresh_guard().await?;
        if self.load().await?.is_some() {
            self.file.remove().map_err(store_error)?;
        }
        Ok(())
    }

    async fn acquire_refresh_guard(&self) -> Result<Option<CredentialRefreshGuard>, AuthError> {
        let session = self.file.clone();
        tokio::task::spawn_blocking(move || {
            let file = session.lock_file().map_err(store_error)?;
            file.lock().map_err(store_error)?;
            Ok(Some(CredentialRefreshGuard::new(file)))
        })
        .await
        .map_err(store_error)?
    }
}

fn http(manager: AuthorizationManager) -> Result<Client> {
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(15))
        .build()?;
    Ok(AuthClient::new(client, manager))
}

pub async fn restore(store: SessionFile) -> Result<Client> {
    let mut manager = AuthorizationManager::new(SERVER).await?;
    manager.set_credential_store(SessionStore::new(store));
    ensure!(
        manager.initialize_from_store().await?,
        AuthError::AuthorizationRequired
    );
    manager.get_access_token().await?;
    http(manager)
}

pub async fn login(store: Option<SessionFile>) -> Result<Client> {
    let mut manager = AuthorizationManager::new(SERVER).await?;
    if let Some(store) = store {
        manager.set_credential_store(SessionStore::new(store));
    }
    let metadata = manager
        .resolve_metadata()
        .await
        .context("Could not load DeepL sign-in details")?;
    manager.set_metadata(metadata.metadata);
    let listener = TcpListener::bind(("127.0.0.1", 0))
        .await
        .context("Could not open the local sign-in connection")?;
    let origin = format!("http://{}", listener.local_addr()?);
    let request =
        AuthorizationRequest::new(format!("{origin}/callback")).with_client_name("DeepL Basic");
    let session = AuthorizationSession::new(manager, request)
        .await
        .map_err(|(_, err)| err)?;
    let authorize = Url::parse(session.get_authorization_url())?;
    let state = authorize
        .query_pairs()
        .find(|(key, _)| key == "state")
        .map(|(_, value)| value.into_owned())
        .context("Could not create the sign-in request")?;
    webbrowser::open(authorize.as_str()).context("Could not open your default browser")?;
    loop {
        let (mut stream, _) = listener.accept().await?;
        let incoming = timeout(
            Duration::from_secs(3),
            read_callback(&mut stream, &origin, &state),
        )
        .await;
        let Ok(Ok(url)) = incoming else {
            respond(&mut stream, "400 Bad Request", "Invalid sign-in request.").await;
            continue;
        };
        if url.query_pairs().any(|(k, _)| k == "error") {
            respond(
                &mut stream,
                "200 OK",
                "Sign-in was canceled. You can return to DeepL Basic.",
            )
            .await;
            bail!("DeepL access was not granted.");
        }
        let result = session.handle_callback_url(url.as_str()).await;
        let message = if result.is_ok() {
            "Signed in. You can return to DeepL Basic."
        } else {
            "Sign-in failed. Return to DeepL Basic and try again."
        };
        respond(&mut stream, "200 OK", message).await;
        result?;
        return http(session.auth_manager);
    }
}

async fn read_callback(stream: &mut TcpStream, origin: &str, state: &str) -> Result<Url> {
    let mut reader = BufReader::new(stream.take(8192));
    let mut line = String::new();
    reader.read_line(&mut line).await?;
    let mut parts = line.split_whitespace();
    ensure!(parts.next() == Some("GET"));
    let target = parts.next().context("Missing callback address")?;
    ensure!(target.starts_with("/callback?"));
    let url = Url::parse(&format!("{origin}{target}"))?;
    ensure!(
        url.query_pairs()
            .any(|(key, val)| key == "state" && val == state)
    );
    let mut host_ok = false;
    loop {
        line.clear();
        ensure!(reader.read_line(&mut line).await? > 0);
        if line == "\r\n" {
            break;
        }
        if let Some((key, value)) = line.split_once(':')
            && key.eq_ignore_ascii_case("host")
        {
            host_ok = Some(value.trim()) == origin.strip_prefix("http://");
        }
    }
    ensure!(host_ok);
    Ok(url)
}

async fn respond(stream: &mut TcpStream, status: &str, message: &str) {
    let reply = format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/plain; charset=utf-8\r\nCache-Control: no-store\r\nReferrer-Policy: no-referrer\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{message}",
        message.len()
    );
    let _ = stream.write_all(reply.as_bytes()).await;
}

pub fn needs_login(error: &anyhow::Error) -> bool {
    if let Some(err) = error.downcast_ref::<rmcp::service::ClientInitializeError>() {
        return err.is_authorization_required();
    }
    if let Some(err) = error.downcast_ref::<rmcp::ServiceError>() {
        return err.is_authorization_required();
    }
    matches!(
        error.downcast_ref::<AuthError>(),
        Some(
            AuthError::AuthorizationRequired
                | AuthError::TokenExpired
                | AuthError::TokenRefreshRejected(_)
        )
    )
}

pub async fn timed<T>(duration: Duration, future: impl Future<Output = Result<T>>) -> Result<T> {
    timeout(duration, future)
        .await
        .map_err(|_| anyhow!("The request timed out. Try again."))?
}
