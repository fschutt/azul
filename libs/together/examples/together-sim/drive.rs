//! The drive of the test: a folder on one machine that all members read and write, each request with a delay like
//! that of a storage service. It stands for the shared drive, and knows nothing of documents.

use std::{
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::Duration,
};

use azlin_space_kit::ServiceFolder;
use azul_storage::{ByteRange, Drive, DriveError, ListPage, ListRequest, ObjectInfo, Precondition};
use iroh::{endpoint::Connection, Endpoint, EndpointAddr};
use tokio::runtime::Runtime;

use crate::net;

pub const ALPN: &[u8] = b"together-sim-drive/1";
const MAX: usize = 80 << 20;

fn put(out: &mut Vec<u8>, bytes: &[u8]) {
    out.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
    out.extend_from_slice(bytes);
}

fn take<'a>(from: &mut &'a [u8]) -> &'a [u8] {
    let Some((len, rest)) = from.split_first_chunk::<4>() else { return &[] };
    let (head, tail) = rest.split_at((u32::from_le_bytes(*len) as usize).min(rest.len()));
    *from = tail;
    head
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

fn info(o: &ObjectInfo) -> String {
    format!("{}\t{}\t{}\t{}", o.key, o.size, o.modified.unwrap_or(0), o.etag.clone().unwrap_or_default())
}

fn read_info(line: &str) -> Option<ObjectInfo> {
    let mut parts = line.split('\t');
    Some(ObjectInfo {
        key: parts.next()?.to_string(),
        size: parts.next()?.parse().ok()?,
        modified: parts.next()?.parse().ok(),
        etag: parts.next().filter(|e| !e.is_empty()).map(str::to_string),
    })
}

fn answer(drive: &ServiceFolder, question: &[u8]) -> Result<Vec<u8>, DriveError> {
    let (op, mut rest) = question.split_first().ok_or_else(|| DriveError::Protocol("empty".into()))?;
    let key = text(take(&mut rest));
    match op {
        b'g' => drive.get(&key),
        b'p' => drive.put(&key, take(&mut rest)).map(|()| Vec::new()),
        b'a' => drive.put_if(&key, take(&mut rest), &Precondition::Absent).map(|e| e.unwrap_or_default().into_bytes()),
        b'm' => {
            let tag = text(take(&mut rest));
            drive.put_if(&key, take(&mut rest), &Precondition::Matches(tag)).map(|e| e.unwrap_or_default().into_bytes())
        }
        b'd' => drive.delete(&key).map(|()| Vec::new()),
        b'h' => drive.head(&key).map(|o| info(&o).into_bytes()),
        b'l' => {
            let page = drive.list(&ListRequest {
                delimiter: Some(text(take(&mut rest))).filter(|d| !d.is_empty()),
                continuation: Some(text(take(&mut rest))).filter(|d| !d.is_empty()),
                ..ListRequest::recursive(&key)
            })?;
            let mut out = Vec::new();
            put(&mut out, page.next.unwrap_or_default().as_bytes());
            put(&mut out, page.folders.join("\n").as_bytes());
            put(&mut out, page.objects.iter().map(info).collect::<Vec<_>>().join("\n").as_bytes());
            Ok(out)
        }
        _ => Err(DriveError::Protocol("another question".into())),
    }
}

/// The two hosts of a run hand things to each other over a drive of their own: `post get KEY FILE`, `post put KEY FILE`.
/// It ends with 1 when the thing is not there, and with 3 when nobody answers.
pub fn post(args: &crate::person::Args) -> i32 {
    let get = |name| crate::person::get(args, name);
    let rt = net::runtime();
    let dir = PathBuf::from(get("dir"));
    std::fs::create_dir_all(&dir).expect("a folder");
    let (endpoint, me) = net::bind(&rt, crate::person::endpoint_key(&dir), ALPN, false);
    if get("do") == "who" {
        println!("{}", me.node);
        return 0;
    }
    let place = azul_room_core::find::Place::read(get("place").trim()).expect("a place");
    let addr = net::address(&place).expect("an address");
    let drive = FarDrive { rt, endpoint, addr, conn: std::sync::Mutex::new(None), off: Arc::default() };
    let done = match get("do") {
        "get" => drive.get(get("key")).map(|bytes| std::fs::write(get("file"), bytes).expect("written")),
        _ => drive.put(get("key"), &std::fs::read(get("file")).expect("a file")),
    };
    match done {
        Ok(()) => 0,
        Err(DriveError::NotFound { .. }) => 1,
        Err(e) => {
            eprintln!("{e}");
            3
        }
    }
}

/// Serves `folder` until the program is ended. `allow`: the only endpoint that is answered; `relay`: the only relay.
pub fn serve(folder: PathBuf, key: [u8; 32], tell: &std::path::Path, allow: Option<String>, relay: Option<&str>) {
    let rt = net::runtime();
    let mode = relay.map_or(iroh::RelayMode::Default, |url| iroh::RelayMode::custom([url.parse().expect("a relay")]));
    let (endpoint, place) = net::bind_at(&rt, key, ALPN, true, mode);
    std::fs::write(tell, place.word()).expect("the place is written");
    let drive = Arc::new(ServiceFolder::new(folder));
    rt.block_on(async move {
        while let Some(incoming) = endpoint.accept().await {
            let drive = Arc::clone(&drive);
            let allow = allow.clone();
            tokio::spawn(async move {
                let Ok(conn) = incoming.await else { return };
                if allow.is_some_and(|only| only != conn.remote_id().to_string()) {
                    conn.close(1u32.into(), b"no");
                    return;
                }
                while let Ok((mut send, mut recv)) = conn.accept_bi().await {
                    let drive = Arc::clone(&drive);
                    tokio::spawn(async move {
                        let Ok(question) = recv.read_to_end(MAX).await else { return };
                        let said = tokio::task::spawn_blocking(move || answer(&drive, &question)).await;
                        let (kind, bytes) = match said {
                            Ok(Ok(bytes)) => (0u8, bytes),
                            Ok(Err(DriveError::NotFound { .. })) => (1, Vec::new()),
                            Ok(Err(DriveError::Conflict { .. })) => (2, Vec::new()),
                            Ok(Err(e)) => (3, e.to_string().into_bytes()),
                            Err(_) => (3, b"stopped".to_vec()),
                        };
                        let _ = send.write_all(&[kind]).await;
                        let _ = send.write_all(&bytes).await;
                        let _ = send.finish();
                    });
                }
            });
        }
    });
}

/// The same drive from another machine.
pub struct FarDrive {
    pub rt: Arc<Runtime>,
    pub endpoint: Endpoint,
    pub addr: EndpointAddr,
    pub conn: std::sync::Mutex<Option<Connection>>,
    pub off: Arc<AtomicBool>,
}

impl FarDrive {
    fn ask(&self, key: &str, question: Vec<u8>) -> Result<Vec<u8>, DriveError> {
        let lost = |e: String| DriveError::Transport(e);
        if self.off.load(Ordering::Relaxed) {
            return Err(lost("no network".into()));
        }
        let kept = self.conn.lock().unwrap().clone().filter(|c| c.close_reason().is_none());
        let ask = async {
            let conn = match kept {
                Some(conn) => conn,
                None => self.endpoint.connect(self.addr.clone(), ALPN).await.map_err(|e| lost(e.to_string()))?,
            };
            *self.conn.lock().unwrap() = Some(conn.clone());
            // The way to a storage service and back.
            tokio::time::sleep(Duration::from_millis(30)).await;
            let (mut send, mut recv) = conn.open_bi().await.map_err(|e| lost(e.to_string()))?;
            send.write_all(&question).await.map_err(|e| lost(e.to_string()))?;
            let _ = send.finish();
            recv.read_to_end(MAX).await.map_err(|e| lost(e.to_string()))
        };
        let answer = self.rt.block_on(async { tokio::time::timeout(Duration::from_secs(20), ask).await });
        let answer = answer.map_err(|_| lost("no answer".into())).and_then(|a| a).inspect_err(|_| {
            *self.conn.lock().unwrap() = None;
        })?;
        match answer.split_first() {
            Some((0, bytes)) => Ok(bytes.to_vec()),
            Some((1, _)) => Err(DriveError::NotFound { key: key.into() }),
            Some((2, _)) => Err(DriveError::Conflict { key: key.into() }),
            Some((_, why)) => Err(DriveError::Io(text(why))),
            None => Err(lost("an empty answer".into())),
        }
    }

    fn question(op: u8, parts: &[&[u8]]) -> Vec<u8> {
        let mut out = vec![op];
        parts.iter().for_each(|p| put(&mut out, p));
        out
    }
}

impl Drive for FarDrive {
    fn list(&self, request: &ListRequest) -> Result<ListPage, DriveError> {
        let delimiter = request.delimiter.clone().unwrap_or_default();
        let from = request.continuation.clone().unwrap_or_default();
        let question = Self::question(b'l', &[request.prefix.as_bytes(), delimiter.as_bytes(), from.as_bytes()]);
        let bytes = self.ask(&request.prefix, question)?;
        let mut rest = &bytes[..];
        let next = Some(text(take(&mut rest))).filter(|n| !n.is_empty());
        let folders = text(take(&mut rest)).lines().map(str::to_string).collect();
        let objects = text(take(&mut rest)).lines().filter_map(read_info).collect();
        Ok(ListPage { folders, objects, next })
    }

    fn get(&self, key: &str) -> Result<Vec<u8>, DriveError> {
        self.ask(key, Self::question(b'g', &[key.as_bytes()]))
    }

    fn get_range(&self, key: &str, range: ByteRange) -> Result<Vec<u8>, DriveError> {
        let all = self.get(key)?;
        let end = range.end.map_or(all.len(), |e| (e as usize + 1).min(all.len()));
        Ok(all.get((range.start as usize).min(end)..end).unwrap_or_default().to_vec())
    }

    fn put(&self, key: &str, bytes: &[u8]) -> Result<(), DriveError> {
        self.ask(key, Self::question(b'p', &[key.as_bytes(), bytes])).map(|_| ())
    }

    fn put_if(&self, key: &str, bytes: &[u8], condition: &Precondition) -> Result<Option<String>, DriveError> {
        let question = match condition {
            Precondition::Absent => Self::question(b'a', &[key.as_bytes(), bytes]),
            Precondition::Matches(tag) => Self::question(b'm', &[key.as_bytes(), tag.as_bytes(), bytes]),
        };
        self.ask(key, question).map(|tag| Some(text(&tag)).filter(|t| !t.is_empty()))
    }

    fn delete(&self, key: &str) -> Result<(), DriveError> {
        self.ask(key, Self::question(b'd', &[key.as_bytes()])).map(|_| ())
    }

    fn head(&self, key: &str) -> Result<ObjectInfo, DriveError> {
        let bytes = self.ask(key, Self::question(b'h', &[key.as_bytes()]))?;
        read_info(&text(&bytes)).ok_or_else(|| DriveError::Protocol("no object".into()))
    }

    fn conditional_writes(&self) -> bool {
        true
    }
}
