use std::sync::{Mutex, PoisonError};

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{HeaderMap, Method, Request, StatusCode, header};
use openmemory::{App, Config};
use serde_json::{Value, json};
use tower::ServiceExt;
use webauthn_authenticator_rs::WebauthnAuthenticator;
use webauthn_authenticator_rs::prelude::{
    CreationChallengeResponse, RequestChallengeResponse, Url,
};
use webauthn_authenticator_rs::softpasskey::SoftPasskey;

pub(crate) const PUBLIC: &str = "https://memory.test";
pub(crate) const LOCAL: &str = "http://localhost:6366";

pub(crate) struct Server {
    pub(crate) app: App,
    pub(crate) router: Router,
    pub(crate) origin: &'static str,
    folder: tempfile::TempDir,
}

pub(crate) fn server(origin: &'static str) -> Server {
    let folder = tempfile::tempdir().unwrap();
    std::fs::write(
        folder.path().join("openmemory.env"),
        format!("OPENMEMORY_PUBLIC_URL={origin}\n"),
    )
    .unwrap();
    let app = App::open(Config::in_folder(folder.path()).unwrap()).unwrap();
    Server {
        router: openmemory::router(app.clone()),
        app,
        origin,
        folder,
    }
}

impl Server {
    // The path of a fresh link for the owner, or of the first link.
    pub(crate) fn link(&self) -> String {
        let link = openmemory::sign_in_link(&self.app).unwrap();
        link.strip_prefix(self.origin).unwrap().to_owned()
    }

    pub(crate) fn database(&self) -> rusqlite::Connection {
        rusqlite::Connection::open(self.folder.path().join("memory.db")).unwrap()
    }

    pub(crate) fn browser(&self) -> Browser<'_> {
        Browser {
            server: self,
            cookie: None,
            passkey: Mutex::new(SoftPasskey::new(true)),
            key: Mutex::default(),
        }
    }

    pub(crate) async fn owner(&self) -> Browser<'_> {
        let mut browser = self.browser();
        browser.join(&self.link(), "Ada").await;
        browser
    }

    pub(crate) async fn member<'a>(&'a self, owner: &Browser<'_>, name: &str) -> Browser<'a> {
        let page = owner.submit("/access/invitations", &[]).await;
        let link = between(&page.text, &format!("id=\"once\">{}", self.origin), "<");
        let mut browser = self.browser();
        browser.join(&link, name).await;
        browser
    }

    pub(crate) async fn send(&self, request: Request<Body>) -> Reply {
        let response = self.router.clone().oneshot(request).await.unwrap();
        let status = response.status();
        let headers = response.headers().clone();
        let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        let text = String::from_utf8_lossy(&bytes).into_owned();
        let body = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        Reply {
            status,
            headers,
            text,
            body,
        }
    }

    pub(crate) async fn get(&self, path: &str) -> Reply {
        self.send(Request::get(path).body(Body::empty()).unwrap())
            .await
    }

    pub(crate) async fn post_form(&self, path: &str, fields: &[(&str, &str)]) -> Reply {
        let request = Request::post(path)
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .body(Body::from(form(fields)))
            .unwrap();
        self.send(request).await
    }

    pub(crate) async fn post_json(&self, path: &str, body: &Value) -> Reply {
        let request = Request::post(path)
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body.to_string()))
            .unwrap();
        self.send(request).await
    }

    pub(crate) async fn mcp(&self, token: &str, method: &str, params: Value) -> Reply {
        let host = Url::parse(self.origin).unwrap();
        let request = Request::post("/mcp")
            .header(header::HOST, host.host_str().unwrap())
            .header(header::AUTHORIZATION, format!("Bearer {token}"))
            .header(header::CONTENT_TYPE, "application/json")
            .header(header::ACCEPT, "application/json, text/event-stream")
            .body(Body::from(
                json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params}).to_string(),
            ))
            .unwrap();
        self.send(request).await
    }

    pub(crate) async fn tool(&self, token: &str, name: &str, arguments: Value) -> String {
        let reply = self
            .mcp(
                token,
                "tools/call",
                json!({"name": name, "arguments": arguments}),
            )
            .await;
        assert_eq!(reply.status, StatusCode::OK, "{}", reply.text);
        reply.body["result"]["content"][0]["text"]
            .as_str()
            .unwrap_or_else(|| panic!("{}", reply.text))
            .to_owned()
    }

    pub(crate) async fn remember(&self, token: &str, subject: &str, label: &str, text: &str) {
        let lines = json!([{"subject": subject, "label": label, "text": text}]);
        self.tool(token, "remember", json!({ "lines": lines }))
            .await;
    }
}

#[derive(Debug)]
pub(crate) struct Reply {
    pub(crate) status: StatusCode,
    pub(crate) headers: HeaderMap,
    pub(crate) text: String,
    pub(crate) body: Value,
}

impl Reply {
    pub(crate) fn header(&self, name: header::HeaderName) -> &str {
        self.headers
            .get(name)
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default()
    }
}

pub(crate) struct Browser<'a> {
    pub(crate) server: &'a Server,
    pub(crate) cookie: Option<String>,
    passkey: Mutex<SoftPasskey>,
    key: Mutex<Option<(Value, Value)>>,
}

impl Browser<'_> {
    pub(crate) fn request(&self, method: Method, path: &str) -> axum::http::request::Builder {
        let request = Request::builder()
            .method(method)
            .uri(path)
            .header(header::ORIGIN, self.server.origin);
        match &self.cookie {
            Some(cookie) => request.header(header::COOKIE, cookie),
            None => request,
        }
    }

    pub(crate) async fn get(&self, path: &str) -> Reply {
        let request = self.request(Method::GET, path).body(Body::empty()).unwrap();
        self.server.send(request).await
    }

    pub(crate) async fn submit(&self, path: &str, fields: &[(&str, &str)]) -> Reply {
        let request = self
            .request(Method::POST, path)
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .body(Body::from(form(fields)))
            .unwrap();
        self.server.send(request).await
    }

    pub(crate) async fn post(&self, path: &str, body: Value) -> Reply {
        let request = self
            .request(Method::POST, path)
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body.to_string()))
            .unwrap();
        self.server.send(request).await
    }

    pub(crate) fn adopt(&mut self, reply: &Reply) {
        let cookie = reply.header(header::SET_COOKIE);
        self.cookie = cookie.split(';').next().map(str::to_owned);
    }

    pub(crate) fn create(&self, options: &Value) -> Value {
        assert_eq!(options["authenticatorSelection"]["residentKey"], "required");
        // The software passkey cannot keep a key it could find by itself, and refuses to try.
        let handle = options["user"]["id"].clone();
        let mut options = options.clone();
        options["authenticatorSelection"]["residentKey"] = json!("discouraged");
        options["authenticatorSelection"]["requireResidentKey"] = json!(false);
        let options: CreationChallengeResponse =
            serde_json::from_value(json!({ "publicKey": options })).unwrap();
        let origin = Url::parse(self.server.origin).unwrap();
        let mut passkey = self.passkey.lock().unwrap_or_else(PoisonError::into_inner);
        let credential = passkey.do_registration(origin, options).unwrap();
        let credential = serde_json::to_value(credential).unwrap();
        *self.key.lock().unwrap_or_else(PoisonError::into_inner) =
            Some((credential["rawId"].clone(), handle));
        credential
    }

    // The software passkey cannot find itself, so the test names it, as a real one would.
    pub(crate) fn assert(&self, options: &Value) -> Value {
        let (id, handle) = self
            .key
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
            .unwrap();
        let mut options = options.clone();
        options["allowCredentials"] = json!([{"type": "public-key", "id": id}]);
        let options: RequestChallengeResponse =
            serde_json::from_value(json!({ "publicKey": options })).unwrap();
        let origin = Url::parse(self.server.origin).unwrap();
        let mut passkey = self.passkey.lock().unwrap_or_else(PoisonError::into_inner);
        let credential = passkey.do_authentication(origin, options).unwrap();
        let mut credential = serde_json::to_value(credential).unwrap();
        credential["response"]["userHandle"] = handle;
        credential
    }

    // Opens a link, fills the form and makes a passkey.
    pub(crate) async fn join(&mut self, link: &str, name: &str) -> Reply {
        let start = self
            .post(&format!("{link}/start"), json!({ "name": name }))
            .await;
        assert_eq!(start.status, StatusCode::OK, "{}", start.text);
        let credential = self.create(&start.body["options"]);
        let finish = self
            .post(
                link,
                json!({"ceremony": start.body["ceremony"], "credential": credential}),
            )
            .await;
        if finish.status == StatusCode::OK {
            self.adopt(&finish);
        }
        finish
    }

    // A fixed token for an agent on another machine, the way the program there gets it.
    pub(crate) async fn machine(&self, place: &str, agent: &str) -> String {
        let code = self.machine_code().await;
        let reply = self
            .server
            .post_json(
                &format!("/connect/{code}"),
                &json!({"place": place, "agents": [agent]}),
            )
            .await;
        reply.body["tokens"][agent]
            .as_str()
            .unwrap_or_else(|| panic!("{}", reply.text))
            .to_owned()
    }

    pub(crate) async fn machine_code(&self) -> String {
        let page = self.submit("/access/machines", &[]).await;
        between(&page.text, "/connect/", " | sh")
    }
}

pub(crate) fn form(fields: &[(&str, &str)]) -> String {
    url::form_urlencoded::Serializer::new(String::new())
        .extend_pairs(fields)
        .finish()
}

pub(crate) fn between(text: &str, start: &str, end: &str) -> String {
    let found = text
        .split_once(start)
        .and_then(|(_, rest)| rest.split_once(end));
    match found {
        Some((found, _)) => found.to_owned(),
        None => panic!("no {start} in {text}"),
    }
}
