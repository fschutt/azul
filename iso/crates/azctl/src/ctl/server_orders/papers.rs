//! `azctl server papers`: one server gets the new lists of the databases by hand, and the others ask it for them.
//!
//! The servers read these lists from the control database. *Example:* somebody has stolen the token of that database. The operator ends every token of
//! it with `azctl db token rotate --stolen ctl --json > new.json`, and now no server can ask the database for its new token any more. This command
//! brings the answer to one of them: `azctl server papers fra1-s2 --file new.json`.
//!
//! The file needs no protection. Each token in it is sealed to its server, and each paper has the signature of the map key.

use std::io::Read;
use std::path::{Path, PathBuf};

use azinit::contract::orders::{ListCame, MapCame, PapersCame, StoreDone, StoreOrder};
use azinit::s3d::papers::Bundle;
use azlin_client::NODE_ORDER_FILE_MOST;
use azlin_orders::Digest;
use serde::{Deserialize, Serialize};

use super::{odd, Orders};
use crate::ctl::control::Ctl;
use crate::ctl::{map, out};

#[derive(clap::Args, Debug, Clone)]
pub struct PapersArgs {
    /// The server that gets them, by its name or its number. The others ask it.
    pub server: String,
    /// The answer of `azctl db token rotate --stolen ctl --json`. `-` reads it from stdin.
    #[arg(long)]
    pub file: PathBuf,
    #[arg(long, default_value = map::DEFAULT_CLUSTER)]
    pub cluster: String,
}

/// What became of the papers on that server.
#[derive(Debug, Serialize)]
pub(crate) struct PapersDoc {
    pub server: String,
    #[serde(flatten)]
    pub came: PapersCame,
}

/// The part of the answer that counts here.
#[derive(Deserialize)]
struct Answer {
    result: Papers,
}

#[derive(Deserialize)]
struct Papers {
    papers: Bundle,
}

/// Gives them to the server.
///
/// # Errors
/// The file holds none, the server did not take the order, or it did not take every paper. Then the text says which ones it has.
pub(crate) async fn give(ctl: &Ctl, env: &str, args: &PapersArgs) -> anyhow::Result<PapersDoc> {
    // first, because it needs no server
    let papers = read(&args.file)?;
    let file = serde_json::to_vec(&papers)?;
    let bytes = file.len() as u64;
    if bytes > NODE_ORDER_FILE_MOST {
        return Err(out::err(
            out::REFUSED,
            format!("the papers have {bytes} bytes, and a server takes no more than {NODE_ORDER_FILE_MOST} at once"),
        ));
    }
    let order = StoreOrder::TakePapers {
        sha384: Digest::of(&file),
        bytes,
    };
    let orders = Orders::open(ctl, env, &args.cluster).await?;
    let server = orders.server(&args.server)?;
    let done = orders.store(server, order, file).await;
    let name = server.name.clone();
    orders.stop().await;
    match done? {
        StoreDone::Papers(came) => all_taken(PapersDoc { server: name, came }),
        _ => Err(odd(&name)),
    }
}

/// This command follows a theft. Whoever reads "done" goes on and thinks that the old lists count nowhere any more, so a paper that was not taken is an
/// error.
fn all_taken(doc: PapersDoc) -> anyhow::Result<PapersDoc> {
    let map = match &doc.came.map {
        MapCame::Refused { .. } | MapCame::NotWritten => false,
        MapCame::WasNotThere | MapCame::Took | MapCame::Same | MapCame::Older => true,
    };
    let list = |list: &ListCame| match list {
        ListCame::Refused { .. } | ListCame::TwoOfOneNumber => false,
        ListCame::Took | ListCame::Known | ListCame::ServerIsGone => true,
    };
    if map && doc.came.lists.iter().all(list) {
        return Ok(doc);
    }
    let server = &doc.server;
    let each = each(&doc.came);
    Err(out::err(
        out::REFUSED,
        format!("{server} did not take every paper, so the servers do not have all of the new lists yet:\n{each}"),
    ))
}

fn read(file: &Path) -> anyhow::Result<Bundle> {
    let no = |why: String| out::err(out::USAGE, format!("--file {}: {why}", file.display()));
    let from: Box<dyn Read> = if file == Path::new("-") {
        Box::new(std::io::stdin())
    } else {
        Box::new(std::fs::File::open(file).map_err(|why| no(why.to_string()))?)
    };
    // twice what a server takes: the answer around the papers is short
    let most = NODE_ORDER_FILE_MOST * 2;
    let mut text = Vec::new();
    let read = from.take(most + 1).read_to_end(&mut text);
    read.map_err(|why| no(why.to_string()))?;
    if text.len() as u64 > most {
        return Err(no(format!("it is longer than {most} bytes")));
    }
    papers_in(&text).map_err(|why| {
        no(format!(
            "it is no answer of `azctl db token rotate --stolen ctl --json` ({why})"
        ))
    })
}

fn papers_in(answer: &[u8]) -> Result<Bundle, serde_json::Error> {
    serde_json::from_slice::<Answer>(answer).map(|answer| answer.result.papers)
}

/// What a person reads when the server took all of them.
pub(crate) fn text(doc: &PapersDoc) -> String {
    let PapersDoc { server, came } = doc;
    let each = each(came);
    format!("{each}{server} has them, and the other servers get them from it\n")
}

/// A line for each paper.
fn each(came: &PapersCame) -> String {
    let mut said = String::new();
    match &came.map {
        MapCame::WasNotThere => {}
        MapCame::Took => said.push_str("the map: it has the new one\n"),
        MapCame::Same => said.push_str("the map: it had this one\n"),
        MapCame::Older => said.push_str("the map: it has a newer one and keeps that\n"),
        MapCame::Refused { why } => said.push_str(&format!("the map: NOT taken: {why}\n")),
        MapCame::NotWritten => {
            said.push_str("the map: NOT kept: the system disk did not take it, so it is gone after the next start\n");
        }
    }
    for (nr, list) in came.lists.iter().enumerate() {
        let is = match list {
            ListCame::Took => "new".to_string(),
            ListCame::Known => "was there".to_string(),
            ListCame::TwoOfOneNumber => {
                "NOT taken: there is another list with the same number, and that one stays".into()
            }
            ListCame::ServerIsGone => "its server was removed from the cluster".to_string(),
            ListCame::Refused { why } => format!("NOT taken: {why}"),
        };
        said.push_str(&format!("list {}: {is}\n", nr + 1));
    }
    said
}

#[cfg(test)]
#[path = "papers_tests.rs"]
mod tests;
