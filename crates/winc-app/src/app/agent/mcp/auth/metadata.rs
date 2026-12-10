//! Resource and issuer discovery for the MCP authorization code flow.
use super::*;

const RESOURCE: &str = "/.well-known/oauth-protected-resource";
const OAUTH: &str = "/.well-known/oauth-authorization-server";
const OIDC: &str = "/.well-known/openid-configuration";

pub(super) struct Metadata {
    pub(super) issuer: String,
    pub(super) expect_issuer: bool,
    pub(super) authorization: Uri,
    pub(super) token: Uri,
    pub(super) scopes: String,
    registration: Option<Uri>,
}

pub(super) fn canonical(uri: &Uri) -> String {
    let origin = http::origin(uri).to_ascii_lowercase();
    let path = uri
        .path_and_query()
        .map_or("", ::http::uri::PathAndQuery::as_str);
    if path == "/" {
        origin
    } else {
        format!("{origin}{path}")
    }
}

fn scope(value: &str) -> bool {
    !value.is_empty()
        && value
            .bytes()
            .all(|b| matches!(b, b'!' | b'#'..=b'[' | b']'..=b'~'))
}

pub(in crate::app::agent::mcp) fn bearer_param(headers: &[String], name: &str) -> Option<String> {
    for header in headers {
        let mut bearer = false;
        let mut quoted = false;
        let mut escaped = false;
        let parts = header.split(|c| {
            if escaped {
                escaped = false;
                return false;
            }
            match c {
                '\\' if quoted => escaped = true,
                '"' => quoted = !quoted,
                ',' if !quoted => return true,
                _ => {}
            }
            false
        });
        for part in parts {
            let part = part.trim();
            let Some((left, value)) = part.split_once('=') else {
                bearer = part.eq_ignore_ascii_case("Bearer");
                continue;
            };
            let left = left.trim_end();
            let key = if let Some((scheme, param)) = left.split_once(char::is_whitespace) {
                bearer = scheme.eq_ignore_ascii_case("Bearer");
                param.trim_start()
            } else {
                left
            };
            if bearer && key.eq_ignore_ascii_case(name) {
                let value = value.trim();
                if let Some(inside) = value.strip_prefix('"').and_then(|v| v.strip_suffix('"')) {
                    let mut result = String::new();
                    let mut chars = inside.chars();
                    while let Some(c) = chars.next() {
                        result.push(if c == '\\' { chars.next()? } else { c });
                    }
                    return Some(result);
                }
                return Some(value.to_owned());
            }
        }
    }
    None
}

fn strings<'a>(doc: &'a Json, key: &str) -> impl Iterator<Item = &'a str> {
    doc.get(key)
        .and_then(Json::as_array)
        .into_iter()
        .flatten()
        .filter_map(Json::as_str)
}

fn get(target: &Target<'_>, endpoint: &str, cancel: &Cancel) -> Result<Json, Error> {
    http::json(
        "GET",
        &target.endpoint(endpoint)?,
        None,
        target.timeout,
        cancel,
    )
}

fn resource_metadata(
    target: &Target<'_>,
    headers: &[String],
    cancel: &Cancel,
) -> Result<Json, Error> {
    if let Some(url) = bearer_param(headers, "resource_metadata") {
        return get(target, &url, cancel);
    }
    let origin = http::origin(&target.resource);
    let root = format!("{origin}{RESOURCE}");
    let path = target.resource.path();
    if !matches!(path, "" | "/") {
        match get(target, &format!("{root}{path}"), cancel) {
            Err(Error::Http(404 | 410, _)) => {}
            found => return found,
        }
    }
    get(target, &root, cancel)
}

fn issuer_metadata(target: &Target<'_>, identifier: &str, cancel: &Cancel) -> Result<Json, Error> {
    let issuer = target.endpoint(identifier)?;
    if issuer.query().is_some() {
        return Err(Error::Invalid);
    }
    let origin = http::origin(&issuer);
    let path = issuer.path().trim_end_matches('/');
    let mut urls = vec![
        format!("{origin}{OAUTH}{path}"),
        format!("{origin}{OIDC}{path}"),
    ];
    if !path.is_empty() {
        urls.push(format!("{origin}{path}{OIDC}"));
    }
    for url in urls {
        match get(target, &url, cancel) {
            Ok(result) if result.get("issuer").and_then(Json::as_str) == Some(identifier) => {
                return Ok(result);
            }
            Err(Error::Cancelled | Error::TimedOut) => {
                return Err(if cancel.is_cancelled() {
                    Error::Cancelled
                } else {
                    Error::TimedOut
                });
            }
            _ => {}
        }
    }
    Err(Error::OAuth(t!("agent-mcp-oauth-metadata")))
}

pub(super) fn discover(
    target: &Target<'_>,
    headers: &[String],
    cancel: &Cancel,
) -> Result<Metadata, Error> {
    let resource = resource_metadata(target, headers, cancel)?;
    let claimed = resource
        .get("resource")
        .and_then(Json::as_str)
        .ok_or(Error::Invalid)?;
    if canonical(&target.endpoint(claimed)?) != canonical(&target.resource) {
        return Err(Error::Invalid);
    }
    let scopes = if !target.scopes.is_empty() {
        target.scopes.join(" ")
    } else if let Some(challenge) = bearer_param(headers, "scope") {
        challenge
    } else {
        strings(&resource, "scopes_supported")
            .collect::<Vec<_>>()
            .join(" ")
    };
    if !scopes.split(' ').filter(|s| !s.is_empty()).all(scope) {
        return Err(Error::Invalid);
    }

    let mut error = Error::OAuth(t!("agent-mcp-oauth-metadata"));
    for issuer in strings(&resource, "authorization_servers").take(4) {
        let found = issuer_metadata(target, issuer, cancel)
            .and_then(|doc| Metadata::from(target, issuer, &doc, &scopes));
        match found {
            Ok(meta) => return Ok(meta),
            Err(err @ (Error::Cancelled | Error::TimedOut)) => return Err(err),
            Err(err) => error = err,
        }
    }
    Err(error)
}

impl Metadata {
    fn from(target: &Target<'_>, issuer: &str, doc: &Json, scopes: &str) -> Result<Self, Error> {
        if !strings(doc, "code_challenge_methods_supported").any(|s| s == "S256") {
            return Err(Error::OAuth(t!("agent-mcp-oauth-pkce")));
        }
        if doc.get("token_endpoint_auth_methods_supported").is_some()
            && !strings(doc, "token_endpoint_auth_methods_supported").any(|s| s == "none")
        {
            return Err(unsupported());
        }
        let endpoint =
            |key| target.endpoint(doc.get(key).and_then(Json::as_str).ok_or(Error::Invalid)?);
        let authorization = endpoint("authorization_endpoint")?;
        let reserved = [
            "response_type",
            "client_id",
            "redirect_uri",
            "code_challenge",
            "code_challenge_method",
            "state",
            "resource",
            "scope",
        ];
        if let Some(query) = authorization.query()
            && browser::params(query)
                .is_none_or(|fields| fields.keys().any(|key| reserved.contains(&key.as_str())))
        {
            return Err(Error::Invalid);
        }
        let registration = doc
            .get("registration_endpoint")
            .and_then(Json::as_str)
            .and_then(|s| target.endpoint(s).ok());
        if target.client_id.is_none() && registration.is_none() {
            return Err(Error::OAuth(t!("agent-mcp-oauth-client")));
        }
        Ok(Self {
            issuer: issuer.to_owned(),
            authorization,
            token: endpoint("token_endpoint")?,
            registration,
            expect_issuer: doc
                .get("authorization_response_iss_parameter_supported")
                .and_then(Json::as_bool)
                == Some(true),
            scopes: scopes.to_owned(),
        })
    }

    pub(super) fn client(
        &self,
        target: &Target<'_>,
        redirect: &str,
        cancel: &Cancel,
    ) -> Result<String, Error> {
        if let Some(id) = target.client_id {
            return Ok(id.to_owned());
        }
        let registration = self.registration.as_ref().ok_or_else(unsupported)?;
        let body = Json::object([
            ("client_name", text(winc_version::PRODUCT_NAME)),
            ("redirect_uris", Json::Array(vec![text(redirect)])),
            (
                "grant_types",
                Json::Array(vec![text("authorization_code"), text("refresh_token")]),
            ),
            ("response_types", Json::Array(vec![text("code")])),
            ("token_endpoint_auth_method", text("none")),
        ]);
        let response = http::json(
            "POST",
            registration,
            Some(("application/json", &body.compact())),
            target.timeout,
            cancel,
        )?;
        if response
            .get("token_endpoint_auth_method")
            .and_then(Json::as_str)
            .is_some_and(|method| method != "none")
        {
            return Err(unsupported());
        }
        response
            .get("client_id")
            .and_then(Json::as_str)
            .and_then(secret)
            .map(str::to_owned)
            .ok_or(Error::Invalid)
    }
}
