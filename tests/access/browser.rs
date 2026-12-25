use std::sync::{Mutex, PoisonError};

use axum::body::Body;
use axum::http::{Method, Request, StatusCode, header};
use serde_json::{Value, json};
use webauthn_authenticator_rs::WebauthnAuthenticator;
use webauthn_authenticator_rs::prelude::{
    CreationChallengeResponse, RequestChallengeResponse, Url,
};
use webauthn_authenticator_rs::softpasskey::SoftPasskey;

use crate::support::{Reply, Server, between, form};

pub(crate) struct Browser<'a> {
    pub(crate) server: &'a Server,
    pub(crate) cookie: Option<String>,
    pub(crate) passkey: Mutex<SoftPasskey>,
    pub(crate) key: Mutex<Option<(Value, Value)>>,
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
                "/connect",
                &json!({"code": code, "place": place, "agents": [agent]}),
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
