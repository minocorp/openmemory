use std::collections::BTreeMap;
use std::fmt::Write;
use std::sync::{Arc, Mutex};

use axum::Router;
use axum::body::Bytes;
use axum::extract::State;
use axum::http::{Method, StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};
use tokio::runtime::Runtime;

#[derive(Default)]
struct Bucket {
    objects: BTreeMap<String, Bytes>,
    uploads: BTreeMap<String, BTreeMap<u32, Bytes>>,
    writes: usize,
}

type Shared = Arc<Mutex<Bucket>>;

// As much of S3 as a copy and a restore speak, kept in memory, on a port that can go away.
pub(crate) struct S3 {
    pub(crate) port: u16,
    bucket: Shared,
    running: Option<Runtime>,
}

impl S3 {
    pub(crate) fn down() -> Self {
        Self {
            port: crate::support::free_port(),
            bucket: Shared::default(),
            running: None,
        }
    }

    pub(crate) fn up() -> Self {
        let mut s3 = Self::down();
        s3.start();
        s3
    }

    pub(crate) fn start(&mut self) {
        let runtime = Runtime::new().unwrap();
        let listener = runtime
            .block_on(tokio::net::TcpListener::bind(("127.0.0.1", self.port)))
            .unwrap();
        let app = Router::new()
            .fallback(answer)
            .layer(axum::extract::DefaultBodyLimit::disable())
            .with_state(Arc::clone(&self.bucket));
        runtime.spawn(async move { axum::serve(listener, app).await.unwrap() });
        self.running = Some(runtime);
    }

    pub(crate) fn settings(&self) -> Vec<(&'static str, String)> {
        vec![
            ("OPENMEMORY_COPIES", "s3://bucket/memory".to_owned()),
            (
                "AWS_ENDPOINT_URL",
                format!("http://127.0.0.1:{}", self.port),
            ),
            ("AWS_ALLOW_HTTP", "true".to_owned()),
            ("AWS_ACCESS_KEY_ID", "key".to_owned()),
            ("AWS_SECRET_ACCESS_KEY", "secret".to_owned()),
        ]
    }

    pub(crate) fn object(&self, name: &str) -> Option<Bytes> {
        let key = format!("memory/{name}");
        self.bucket.lock().unwrap().objects.get(&key).cloned()
    }

    pub(crate) fn put(&self, name: &str, bytes: Vec<u8>) {
        let key = format!("memory/{name}");
        self.bucket
            .lock()
            .unwrap()
            .objects
            .insert(key, bytes.into());
    }

    pub(crate) fn names(&self) -> Vec<String> {
        let bucket = self.bucket.lock().unwrap();
        bucket
            .objects
            .keys()
            .map(|key| key.trim_start_matches("memory/").to_owned())
            .collect()
    }

    pub(crate) fn writes(&self) -> usize {
        self.bucket.lock().unwrap().writes
    }
}

async fn answer(State(bucket): State<Shared>, method: Method, uri: Uri, body: Bytes) -> Response {
    let query: BTreeMap<String, String> =
        url::form_urlencoded::parse(uri.query().unwrap_or_default().as_bytes())
            .into_owned()
            .collect();
    let path = uri.path().trim_start_matches('/');
    let key = path.strip_prefix("bucket").unwrap().trim_start_matches('/');
    let mut bucket = bucket.lock().unwrap();
    if method != Method::GET && method != Method::HEAD {
        bucket.writes += 1;
    }
    let tag = [(header::ETAG, "\"1\"")];
    match method.as_str() {
        "GET" if query.contains_key("list-type") => list(&bucket, &query["prefix"]),
        "GET" | "HEAD" => match bucket.objects.get(key) {
            Some(found) => (
                tag,
                [(header::LAST_MODIFIED, "Fri, 25 Dec 2026 05:00:00 GMT")],
                found.clone(),
            )
                .into_response(),
            None => StatusCode::NOT_FOUND.into_response(),
        },
        "PUT" => {
            match query.get("uploadId") {
                Some(upload) => {
                    let number = query["partNumber"].parse().unwrap();
                    let upload = bucket.uploads.entry(upload.clone()).or_default();
                    upload.insert(number, body);
                }
                None => {
                    bucket.objects.insert(key.to_owned(), body);
                }
            }
            tag.into_response()
        }
        "POST" if query.contains_key("uploads") => format!(
            "<InitiateMultipartUploadResult><UploadId>{}</UploadId></InitiateMultipartUploadResult>",
            bucket.writes
        )
        .into_response(),
        "POST" if query.contains_key("delete") => {
            let body = String::from_utf8(body.to_vec()).unwrap();
            let mut deleted = String::new();
            for key in body.split("<Key>").skip(1) {
                let key = key.split_once("</Key>").unwrap().0;
                bucket.objects.remove(key);
                write!(deleted, "<Deleted><Key>{key}</Key></Deleted>").unwrap();
            }
            format!("<DeleteResult>{deleted}</DeleteResult>").into_response()
        }
        "POST" => {
            let parts = bucket.uploads.remove(&query["uploadId"]).unwrap();
            let whole: Vec<u8> = parts.into_values().flatten().collect();
            bucket.objects.insert(key.to_owned(), whole.into());
            "<CompleteMultipartUploadResult><ETag>\"1\"</ETag></CompleteMultipartUploadResult>"
                .into_response()
        }
        _ => {
            bucket.objects.remove(key);
            StatusCode::NO_CONTENT.into_response()
        }
    }
}

fn list(bucket: &Bucket, prefix: &str) -> Response {
    let mut found = String::new();
    for (key, value) in &bucket.objects {
        if key.starts_with(prefix) {
            write!(
                found,
                "<Contents><Key>{key}</Key><Size>{}</Size><ETag>\"1\"</ETag>\
                 <LastModified>2026-12-25T05:00:00.000Z</LastModified></Contents>",
                value.len()
            )
            .unwrap();
        }
    }
    format!("<ListBucketResult>{found}</ListBucketResult>").into_response()
}
