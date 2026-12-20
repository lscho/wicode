//! OAuth credentials live in the OS vault. A refresh keeps the same account binding.
use super::transport::Error;
use super::{
    ApprovalRequest, Cancel, Decision, Json, Path, Registration, Shell, client, http, t, text,
};
use ::http::Uri;
use base64ct::{Base64UrlUnpadded, Encoding};
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use winc_config::McpTransport;

mod browser;
pub(super) mod metadata;

const FORM: &str = "application/x-www-form-urlencoded";

struct Target<'a> {
    resource: Uri,
    id: String,
    client_id: Option<&'a str>,
    scopes: &'a [String],
    timeout: Duration,
}

impl<'a> Target<'a> {
    fn from(server: &'a Registration) -> Result<Option<Self>, Error> {
        let McpTransport::Http {
            url,
            bearer_token_env_var: None,
            oauth_client_id,
            oauth_scopes,
            ..
        } = &server.settings.transport
        else {
            return Ok(None);
        };
        let resource = http::endpoint(url)?;
        if !http::protected_endpoint(&resource) {
            return Ok(None);
        }
        let id = Json::Array(vec![
            text(&server.name),
            text(url),
            oauth_client_id.as_deref().map_or(Json::Null, text),
        ])
        .compact();
        Ok(Some(Self {
            resource,
            id: format!("{:x}", Sha256::digest(id.as_bytes())),
            client_id: oauth_client_id.as_deref(),
            scopes: oauth_scopes,
            timeout: Duration::from_secs(server.settings.timeout),
        }))
    }

    fn load(&self) -> Option<Saved> {
        let value = Json::parse(&crate::credentials::find_mcp(&self.id)?)?;
        let (client, binding) = (
            value.get("client")?.as_str()?,
            value.get("binding")?.as_str()?,
        );
        let token_endpoint = self.endpoint(value.get("token_endpoint")?.as_str()?).ok()?;
        let token = value.get("token")?;
        let access = access_token(token.get("access")?)?.to_owned();
        let refresh = token
            .get("refresh")
            .and_then(Json::as_str)
            .and_then(secret)
            .map(str::to_owned);
        let expires = token
            .get("expiry")
            .and_then(Json::as_number)
            .map(|n| n as u64);
        Some(Saved {
            client: client.to_owned(),
            binding: binding.to_owned(),
            token_endpoint,
            token: Token {
                access,
                refresh,
                expires,
            },
        })
    }

    fn save(&self, saved: &Saved) -> Result<(), Error> {
        let value = Json::object([
            ("client", text(&saved.client)),
            ("binding", text(&saved.binding)),
            ("token_endpoint", text(&saved.token_endpoint.to_string())),
            (
                "token",
                Json::object([
                    ("access", text(&saved.token.access)),
                    (
                        "refresh",
                        saved.token.refresh.as_deref().map_or(Json::Null, text),
                    ),
                    (
                        "expiry",
                        saved
                            .token
                            .expires
                            .map_or(Json::Null, |n| Json::Number(n as f64)),
                    ),
                ]),
            ),
        ]);
        if crate::credentials::save_mcp(&self.id, &value.compact()) {
            Ok(())
        } else {
            Err(vault_error())
        }
    }

    fn lock(&self) -> Result<File, Error> {
        #[cfg(not(test))]
        let root = winc_config::files::cache_dir().ok_or_else(vault_error)?;
        #[cfg(test)]
        let root = std::env::temp_dir().join(format!("winc-mcp-{}", std::process::id()));
        let dir = root.join("mcp-accounts");
        fs::create_dir_all(&dir).map_err(|_| vault_error())?;
        let file = File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(dir.join(&self.id))
            .map_err(|_| vault_error())?;
        file.try_lock().map_err(|err| match err {
            fs::TryLockError::WouldBlock => Error::OAuth(t!("agent-mcp-oauth-busy")),
            fs::TryLockError::Error(_) => vault_error(),
        })?;
        Ok(file)
    }

    fn endpoint(&self, value: &str) -> Result<Uri, Error> {
        let uri = http::endpoint(value)?;
        let local = http::loopback(&uri);
        if local && !http::loopback(&self.resource) || uri.scheme_str() != Some("https") && !local {
            return Err(Error::Settings);
        }
        Ok(uri)
    }

    fn refresh(&self, saved: Saved, cancel: &Cancel) -> Result<Saved, Error> {
        let _lock = self.lock()?;
        let mut current = self.load().ok_or_else(sign_in)?;
        if current.binding != saved.binding || current.token.access != saved.token.access {
            return Ok(current);
        }
        let refresh = current.token.refresh.as_deref().ok_or_else(sign_in)?;
        let resource = metadata::canonical(&self.resource);
        let params = [
            ("grant_type", "refresh_token"),
            ("client_id", &current.client),
            ("refresh_token", refresh),
            ("resource", &resource),
        ];
        current.token = match exchange(
            &current.token_endpoint,
            params,
            Some(refresh),
            self.timeout,
            cancel,
        ) {
            Err(Error::Http(400 | 401 | 403, _)) => return Err(sign_in()),
            other => other?,
        };
        self.save(&current)?;
        Ok(current)
    }
}

struct Saved {
    client: String,
    binding: String,
    token_endpoint: Uri,
    token: Token,
}

struct Token {
    access: String,
    refresh: Option<String>,
    expires: Option<u64>,
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn access_token(value: &Json) -> Option<&str> {
    value.as_str().and_then(secret).filter(|token| {
        token
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-._~+/=".contains(&b))
    })
}

fn secret(value: &str) -> Option<&str> {
    (!value.is_empty() && value.len() <= 32 << 10 && !value.chars().any(char::is_control))
        .then_some(value)
}

fn sign_in() -> Error {
    Error::OAuth(t!("agent-mcp-auth-needed"))
}
fn vault_error() -> Error {
    Error::OAuth(t!("agent-mcp-oauth-vault"))
}
fn unsupported() -> Error {
    Error::OAuth(t!("agent-mcp-auth-unsupported"))
}

fn encode(value: &str) -> String {
    use std::fmt::Write as _;
    let mut result = String::new();
    for b in value.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
            result.push(char::from(b));
        } else {
            let _ = write!(result, "%{b:02X}");
        }
    }
    result
}

fn form<'a>(fields: impl IntoIterator<Item = (&'a str, &'a str)>) -> String {
    fields
        .into_iter()
        .map(|(key, value)| format!("{}={}", encode(key), encode(value)))
        .collect::<Vec<_>>()
        .join("&")
}

fn exchange<'a>(
    endpoint: &Uri,
    fields: impl IntoIterator<Item = (&'a str, &'a str)>,
    old_refresh: Option<&str>,
    timeout: Duration,
    cancel: &Cancel,
) -> Result<Token, Error> {
    let response = http::json(
        "POST",
        endpoint,
        Some((FORM, &form(fields))),
        timeout,
        cancel,
    )?;
    let access = response
        .get("access_token")
        .and_then(access_token)
        .ok_or(Error::Invalid)?;
    if !response
        .get("token_type")
        .and_then(Json::as_str)
        .is_some_and(|kind| kind.eq_ignore_ascii_case("Bearer"))
    {
        return Err(Error::Invalid);
    }
    Ok(Token {
        access: access.to_owned(),
        refresh: response
            .get("refresh_token")
            .and_then(Json::as_str)
            .and_then(secret)
            .or(old_refresh)
            .map(str::to_owned),
        expires: response
            .get("expires_in")
            .and_then(Json::as_number)
            .filter(|n| *n >= 0.0)
            .map(|n| now().saturating_add(n as u64)),
    })
}

pub(super) struct Connection {
    pub(super) client: client::Client,
    pub(super) binding: Option<String>,
}

pub(super) fn connect(
    server: &Registration,
    root: &Path,
    shell: &Shell,
    cancel: &Cancel,
) -> Result<Connection, Error> {
    let connect =
        |token: Option<&str>| client::Client::connect(&server.settings, root, shell, token, cancel);
    let account = Target::from(server)?;
    let Some((target, mut saved)) = account
        .as_ref()
        .and_then(|target| Some((target, target.load()?)))
    else {
        return connect(None).map(|client| Connection {
            client,
            binding: None,
        });
    };
    let expiring = saved
        .token
        .expires
        .is_some_and(|expiry| expiry <= now().saturating_add(15));
    let refreshed = expiring && saved.token.refresh.is_some();
    if refreshed {
        saved = target.refresh(saved, cancel)?;
    }
    let client = match connect(Some(&saved.token.access)) {
        Err(Error::Http(401, _)) if !refreshed => {
            saved = target.refresh(saved, cancel)?;
            connect(Some(&saved.token.access))?
        }
        other => other?,
    };
    Ok(Connection {
        client,
        binding: Some(saved.binding),
    })
}

pub(super) fn check_binding(server: &Registration, binding: Option<&str>) -> Result<(), Error> {
    if let Some(binding) = binding
        && Target::from(server)?
            .and_then(|target| target.load())
            .is_none_or(|saved| saved.binding != binding)
    {
        return Err(Error::ToolChanged);
    }
    Ok(())
}

fn random() -> Result<String, Error> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|_| Error::OAuth(t!("agent-mcp-login-failed")))?;
    Ok(Base64UrlUnpadded::encode_string(&bytes))
}

pub(super) fn login(
    server: &Registration,
    root: &Path,
    shell: &Shell,
    id: &str,
    cancel: &Cancel,
    ask: &dyn Fn(ApprovalRequest) -> Decision,
) -> Result<bool, Error> {
    let target = Target::from(server)?.ok_or_else(unsupported)?;
    if !crate::credentials::available() {
        return Err(vault_error());
    }
    let _lock = target.lock()?;
    let challenges = match client::Client::connect(&server.settings, root, shell, None, cancel) {
        Err(Error::Http(401 | 403, headers)) => headers,
        Ok(_) => Vec::new(),
        Err(error) => return Err(error),
    };
    let meta = metadata::discover(&target, &challenges, cancel)?;
    let browser = browser::Callback::bind()?;
    let redirect = browser.redirect();
    let client = meta.client(&target, &redirect, cancel)?;
    let verifier = random()?;
    let state = random()?;
    let challenge = Base64UrlUnpadded::encode_string(&Sha256::digest(verifier.as_bytes()));
    let resource = metadata::canonical(&target.resource);
    let mut params = vec![
        ("response_type", "code"),
        ("client_id", &client),
        ("redirect_uri", &redirect),
        ("code_challenge", &challenge),
        ("code_challenge_method", "S256"),
        ("state", &state),
        ("resource", &resource),
    ];
    if !meta.scopes.is_empty() {
        params.push(("scope", &meta.scopes));
    }
    let separator = if meta.authorization.query().is_some() {
        '&'
    } else {
        '?'
    };
    let url = format!("{}{separator}{}", meta.authorization, form(params));
    let answer = ask(ApprovalRequest {
        project_visual: false,
        command_review: None,
        call_id: id.to_owned(),
        tool: "mcp_login".into(),
        title: t!("agent-mcp-login-title", name = server.name.as_str()),
        detail: format!(
            "{}\n{}",
            http::origin(&meta.authorization),
            browser.launch()
        ),
        choices: vec![],
        diff: vec![],
        edit: None,
        elicitation: None,
    });
    if cancel.is_cancelled() {
        return Err(Error::Cancelled);
    }
    match answer {
        Decision::Allow => {}
        _ => return Ok(false),
    }
    let code = browser.wait(&url, &state, &meta.issuer, meta.expect_issuer, cancel)?;
    let params = [
        ("grant_type", "authorization_code"),
        ("client_id", client.as_str()),
        ("code", &code),
        ("redirect_uri", &redirect),
        ("code_verifier", &verifier),
        ("resource", &resource),
    ];
    let token = exchange(&meta.token, params, None, target.timeout, cancel)?;
    // Verify the issued token against the configured MCP resource before replacing its login.
    let _client =
        client::Client::connect(&server.settings, root, shell, Some(&token.access), cancel)?;
    if cancel.is_cancelled() {
        return Err(Error::Cancelled);
    }
    target.save(&Saved {
        client,
        binding: random()?,
        token_endpoint: meta.token,
        token,
    })?;
    Ok(true)
}

pub(super) fn logout(server: &Registration) -> Result<(), Error> {
    let target = Target::from(server)?.ok_or_else(unsupported)?;
    if !crate::credentials::available() {
        return Err(vault_error());
    }
    let _lock = target.lock()?;
    if crate::credentials::forget_mcp(&target.id) {
        Ok(())
    } else {
        Err(vault_error())
    }
}
