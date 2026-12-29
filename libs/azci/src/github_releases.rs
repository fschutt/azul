//! The releases of a repository as folders of this machine, in the words of GitHub's API (`github_api.rs`).
//!
//! `releases/<tag>-<number>/release.json` says what a release is, and `files/` beside it has what was uploaded, by its name. A draft is not found
//! by its tag, a tag has one release, and a file that is there is not written over: the caller removes it first, as at GitHub.

use std::{
    fs::{self, File},
    io::Read,
    path::{Path, PathBuf},
};

use azul_crypto::{
    hash::{HashAlg, Hasher},
    vectors::encode_hex,
};
use serde_json::{json, Value};

use crate::{
    door::{Asked, Provided, Reply},
    door_http::Answer,
    github_api::{broken, but, encoded, good, missing, number_of, only_here, paged, question, unknown, wrote, Local, Said},
};

/// What the report says when a release was asked for that this machine does not have.
static NONE_HERE: &str = "no such release on this machine; GitHub was not asked";
const MOST_RELEASES: usize = 5_000;
const MOST_FILES: usize = 1_000;
/// The largest file of a release, as at GitHub.
const LARGEST_FILE: u64 = 2 << 30;

struct Release {
    folder: PathBuf,
    record: Value,
}

fn is_file_name(name: &str) -> bool {
    !name.is_empty() && name.len() <= 200 && !name.starts_with('.') && !name.contains(['/', '\\', '\0', ':']) && !name.contains(char::is_control)
}

fn is_tag(name: &str) -> bool {
    !name.is_empty() && name.len() <= 200 && !name.starts_with(['-', '/', '.']) && !name.ends_with(['/', '.']) && !name.contains("..") && !name.contains("//") && !name.contains([' ', '~', '^', ':', '?', '*', '[', '\\']) && !name.contains(char::is_control)
}

fn invalid(field: &str, code: &str) -> Answer {
    Answer::json(422, &json!({"message": "Validation Failed", "errors": [{"resource": "Release", "field": field, "code": code}], "status": "422"}))
}

impl Local {
    /// The releases, the newest first.
    fn releases(&self) -> Result<Vec<Release>, Answer> {
        let mut found = Vec::new();
        for entry in fs::read_dir(self.folder().join("releases")).into_iter().flatten().flatten() {
            let record = self.record(&entry.path().join("release.json"), Value::Null)?;
            if record.is_object() {
                found.push(Release { folder: entry.path(), record });
            }
        }
        found.sort_by_key(|one| std::cmp::Reverse((one.record["at"].as_u64(), one.record["id"].as_u64())));
        Ok(found)
    }

    /// The releases as `gh release list` asks for them.
    pub fn releases_of_graphql(&self) -> Result<Vec<Value>, Answer> {
        let latest = self.latest().ok().map(|one| one.record["id"].clone());
        Ok(self
            .releases()?
            .iter()
            .map(|one| {
                let at = crate::clock::iso_time(one.record["at"].as_u64().unwrap_or(0));
                let name = one.record["name"].as_str().unwrap_or("");
                json!({"__typename": "Release", "databaseId": one.record["id"], "id": format!("RE_{}", one.record["id"]), "url": self.page(&format!("/releases/tag/{}", encoded_path(one.record["tag"].as_str().unwrap_or("")))), "name": name, "tagName": one.record["tag"], "isDraft": one.record["draft"], "isLatest": Some(&one.record["id"]) == latest.as_ref(), "isPrerelease": one.record["prerelease"], "isImmutable": false, "createdAt": at, "publishedAt": at})
            })
            .collect())
    }

    fn release(&self, fits: impl Fn(&Value) -> bool) -> Result<Release, Answer> {
        self.releases()?.into_iter().find(|one| fits(&one.record)).ok_or_else(missing)
    }

    fn by_number(&self, id: &str) -> Result<Release, Answer> {
        self.release(|record| record["id"].as_u64().is_some_and(|there| there.to_string() == id))
    }

    fn by_tag(&self, tag: &str) -> Result<Release, Answer> {
        self.release(|record| record["tag"] == json!(tag) && record["draft"] == json!(false))
    }

    fn latest(&self) -> Result<Release, Answer> {
        self.release(|record| record["draft"] == json!(false) && record["prerelease"] == json!(false))
    }

    fn asset_json(&self, record: &Value, asset: &Value) -> Value {
        let (id, name) = (&asset["id"], asset["name"].as_str().unwrap_or(""));
        json!({
            "id": id, "name": name, "label": asset["label"], "size": asset["size"], "digest": asset["digest"], "content_type": asset["type"], "state": "uploaded", "download_count": 0,
            "created_at": asset["at"], "updated_at": asset["at"], "url": self.url(&format!("/releases/assets/{id}")),
            "browser_download_url": self.page(&format!("/releases/download/{}/{}", encoded_path(record["tag"].as_str().unwrap_or("")), encoded(name))),
        })
    }

    fn release_json(&self, one: &Release) -> Value {
        let record = &one.record;
        let id = &record["id"];
        let at = crate::clock::iso_time(record["at"].as_u64().unwrap_or(0));
        let tag = encoded_path(record["tag"].as_str().unwrap_or(""));
        json!({
            "id": id, "node_id": format!("RE_{id}"), "immutable": false, "tag_name": record["tag"], "name": record["name"], "body": record["body"], "draft": record["draft"], "prerelease": record["prerelease"], "target_commitish": record["target"],
            "created_at": at, "published_at": if record["draft"] == json!(false) { json!(at) } else { Value::Null }, "author": {"login": "github-actions[bot]"},
            "url": self.url(&format!("/releases/{id}")), "html_url": self.page(&format!("/releases/tag/{tag}")), "assets_url": self.url(&format!("/releases/{id}/assets")),
            "upload_url": format!("https://uploads.github.com/repos/{}/releases/{id}/assets{{?name,label}}", self.repository),
            "assets": assets_of(record).iter().map(|asset| self.asset_json(record, asset)).collect::<Vec<_>>(),
        })
    }

    /// Takes over what a question says about a release.
    fn change(&self, record: &mut Value, asked: &Value) -> Result<(), Answer> {
        for (key, name) in [("tag_name", "tag"), ("target_commitish", "target"), ("name", "name"), ("body", "body")] {
            match &asked[key] {
                Value::Null => {}
                Value::String(text) => record[name] = json!(text),
                _ => return Err(invalid(key, "invalid")),
            }
        }
        for key in ["draft", "prerelease"] {
            match &asked[key] {
                Value::Null => {}
                Value::Bool(value) => record[key] = json!(value),
                _ => return Err(invalid(key, "invalid")),
            }
        }
        if record["tag"].as_str().is_none_or(|tag| !is_tag(tag)) {
            return Err(invalid("tag_name", "custom"));
        }
        Ok(())
    }

    fn create(&self, body: &mut dyn Read) -> Said {
        let asked = question(body)?;
        let mut asked = asked;
        let generated = asked["generate_release_notes"] == json!(true);
        if generated {
            let notes = self.notes_for(asked["tag_name"].as_str().unwrap_or(""), asked["previous_tag_name"].as_str(), asked["target_commitish"].as_str())?;
            let own = asked["body"].as_str().filter(|text| !text.is_empty()).map(|text| format!("{text}\n\n")).unwrap_or_default();
            asked["body"] = json!(own + notes["body"].as_str().unwrap_or(""));
        }
        let said = self.locked(|folder| {
            let now = crate::clock::now_ms();
            let mut record = json!({"tag": null, "target": self.facts.field("sha"), "name": null, "body": null, "draft": false, "prerelease": false, "at": now, "assets": []});
            self.change(&mut record, &asked)?;
            let tag = record["tag"].as_str().unwrap_or("").to_string();
            let there = self.releases()?;
            if there.len() >= MOST_RELEASES {
                return Err(broken("too many releases are kept"));
            }
            if record["draft"] == json!(false) && there.iter().any(|one| one.record["tag"] == json!(tag) && one.record["draft"] == json!(false)) {
                return Err(invalid("tag_name", "already_exists"));
            }
            let id = number_of(&["release", &tag, &now.to_string(), &there.len().to_string()]);
            record["id"] = json!(id);
            let safe: String = tag.chars().map(|c| if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.') { c } else { '_' }).collect();
            let one = Release { folder: folder.join("releases").join(format!("{safe}-{id}")), record };
            crate::private::make_folder(&one.folder.join("files")).map_err(|e| broken(crate::fsio::io_error(&one.folder, &e)))?;
            self.keep(&one.folder.join("release.json"), &one.record)?;
            wrote(Answer::json(201, &self.release_json(&one)), format!("the {} {tag}, kept in {}", if one.record["draft"] == json!(true) { "draft" } else { "release" }, one.folder.display()))
        });
        if generated && said.is_ok() { but(said, "release notes from the commits, without pull requests") } else { said }
    }

    fn edit(&self, id: &str, body: &mut dyn Read) -> Said {
        let asked = question(body)?;
        self.locked(|_| {
            let mut one = self.by_number(id)?;
            self.change(&mut one.record, &asked)?;
            if one.record["draft"] == json!(false) && self.releases()?.iter().any(|other| other.record["id"] != one.record["id"] && other.record["tag"] == one.record["tag"] && other.record["draft"] == json!(false)) {
                return Err(invalid("tag_name", "already_exists"));
            }
            self.keep(&one.folder.join("release.json"), &one.record)?;
            wrote(Answer::json(200, &self.release_json(&one)), format!("the release {}, changed on this machine", one.record["tag"].as_str().unwrap_or("")))
        })
    }

    fn remove(&self, id: &str) -> Said {
        self.locked(|folder| {
            let one = self.by_number(id)?;
            // it goes out of the list first: a folder that is gone by half is no release
            let away = folder.join(format!("gone-{id}"));
            fs::rename(&one.folder, &away).and_then(|()| fs::remove_dir_all(&away)).map_err(|e| broken(crate::fsio::io_error(&one.folder, &e)))?;
            wrote(empty(), format!("the release {} is gone, on this machine", one.record["tag"].as_str().unwrap_or("")))
        })
    }

    fn upload(&self, asked: &Asked<'_>, id: &str, body: &mut dyn Read) -> Said {
        let name = asked.asks("name").filter(|name| is_file_name(name)).ok_or_else(|| invalid("name", "invalid"))?.to_string();
        let one = self.by_number(id)?;
        if assets_of(&one.record).iter().any(|asset| asset["name"] == json!(name)) {
            return Err(invalid("name", "already_exists"));
        }
        // read before the lock: a slow upload does not hold up the others
        let part = one.folder.join(format!("{}.part", crate::door_secrets::word("").map_err(broken)?));
        let taken = take(body, &part);
        let (size, digest) = match taken {
            Ok(taken) => taken,
            Err(answer) => {
                let _ = fs::remove_file(&part);
                return Err(answer);
            }
        };
        let said = self.locked(|_| {
            let mut one = self.by_number(id)?;
            let mut list = assets_of(&one.record);
            if list.iter().any(|asset| asset["name"] == json!(name)) {
                return Err(invalid("name", "already_exists"));
            }
            if list.len() >= MOST_FILES {
                return Err(broken("the release has too many files"));
            }
            let now = crate::clock::now_ms();
            let asset = json!({
                "id": number_of(&["asset", id, &name, &now.to_string()]), "name": name, "label": asked.asks("label"), "size": size, "digest": format!("sha256:{digest}"),
                "type": asked.head.header("content-type").unwrap_or("application/octet-stream"), "at": crate::clock::iso_time(now),
            });
            let to = one.folder.join("files").join(&name);
            crate::disk_names::check_beside(&to).map_err(broken)?;
            fs::rename(&part, &to).map_err(|e| broken(crate::fsio::io_error(&to, &e)))?;
            list.push(asset.clone());
            one.record["assets"] = json!(list);
            self.keep(&one.folder.join("release.json"), &one.record)?;
            wrote(Answer::json(201, &self.asset_json(&one.record, &asset)), format!("{name} ({size} bytes) of the release {}, kept in {}", one.record["tag"].as_str().unwrap_or(""), one.folder.join("files").display()))
        });
        let _ = fs::remove_file(&part);
        said
    }

    fn asset(&self, id: &str) -> Result<(Release, Value), Answer> {
        self.releases()?.into_iter().find_map(|one| assets_of(&one.record).into_iter().find(|asset| asset["id"].as_u64().is_some_and(|there| there.to_string() == id)).map(|asset| (one, asset))).ok_or_else(missing)
    }

    fn drop_asset(&self, id: &str) -> Said {
        self.locked(|_| {
            let (mut one, asset) = self.asset(id)?;
            let list: Vec<Value> = assets_of(&one.record).into_iter().filter(|other| other["id"] != asset["id"]).collect();
            one.record["assets"] = json!(list);
            self.keep(&one.folder.join("release.json"), &one.record)?;
            let name = asset["name"].as_str().unwrap_or("");
            let _ = fs::remove_file(one.folder.join("files").join(name));
            wrote(empty(), format!("{name} of the release {} is gone, on this machine", one.record["tag"].as_str().unwrap_or("")))
        })
    }
}

fn empty() -> Answer {
    Answer { status: 204, headers: Vec::new(), body: Vec::new() }
}

fn assets_of(record: &Value) -> Vec<Value> {
    record["assets"].as_array().cloned().unwrap_or_default()
}

/// A tag in an address keeps its slashes.
fn encoded_path(text: &str) -> String {
    text.split('/').map(encoded).collect::<Vec<_>>().join("/")
}

/// Writes a body into a file: its size and its SHA-256.
fn take(body: &mut dyn Read, to: &Path) -> Result<(u64, String), Answer> {
    let failed = |e: std::io::Error| broken(crate::fsio::io_error(to, &e));
    let mut file = crate::private::create_new(to).map_err(failed)?;
    let mut sum = Hasher::new(HashAlg::Sha256);
    let mut buffer = vec![0u8; 256 * 1024];
    let mut size = 0u64;
    loop {
        let got = body.read(&mut buffer).map_err(|_| Answer::error(400, "azci: the file was cut"))?;
        if got == 0 {
            break;
        }
        size += got as u64;
        if size > LARGEST_FILE {
            return Err(Answer::error(413, "azci: a file of a release has at most 2 GiB"));
        }
        sum.update(&buffer[..got]);
        std::io::Write::write_all(&mut file, &buffer[..got]).map_err(failed)?;
    }
    file.sync_all().map_err(failed)?;
    Ok((size, encode_hex(&sum.finalize().bytes)))
}

fn given(one: &Release, asset: &Value) -> Said {
    let name = asset["name"].as_str().filter(|name| is_file_name(name)).ok_or_else(missing)?;
    let path = one.folder.join("files").join(name);
    let file = File::open(&path).map_err(|e| broken(crate::fsio::io_error(&path, &e)))?;
    let bytes = file.metadata().map_err(broken)?.len();
    let headers = vec![("Content-Type".to_string(), "application/octet-stream".to_string()), ("Content-Disposition".to_string(), format!("attachment; filename=\"{}\"", encoded(name)))];
    Ok(Provided { reply: Reply::File { headers, file, bytes }, wrote: None, unknown: None })
}

/// The calls under `repos/OWNER/NAME/releases`; `None`: the call is another one.
pub fn answer(local: &Local, asked: &Asked<'_>, rest: &[&str], body: &mut dyn Read) -> Option<Said> {
    let ["releases", rest @ ..] = rest else { return None };
    let show = |one: Result<Release, Answer>| one.and_then(|one| good(&local.release_json(&one)));
    Some(match (asked.method, rest) {
        ("POST", [id, "assets"]) if asked.host == "uploads.github.com" => local.upload(asked, id, body),
        ("GET", []) => only_here(local.releases().and_then(|list| paged(asked, list.iter().map(|one| local.release_json(one)).collect(), None)), NONE_HERE),
        ("POST", []) => local.create(body),
        ("GET", ["latest"]) => only_here(show(local.latest()), NONE_HERE),
        ("GET", ["tags", tag @ ..]) => only_here(show(local.by_tag(&tag.join("/"))), NONE_HERE),
        ("GET", ["assets", id]) => local.asset(id).and_then(|(one, asset)| {
            if asked.head.header("accept").is_some_and(|accept| accept.contains("application/octet-stream")) {
                let name = encoded(asset["name"].as_str().unwrap_or(""));
                return Ok(Provided::whole(Answer { status: 302, headers: vec![("Location".to_string(), format!("https://api.github.com/azci/assets/{id}/{name}"))], body: Vec::new() }));
            }
            good(&local.asset_json(&one.record, &asset))
        }),
        ("DELETE", ["assets", id]) => local.drop_asset(id),
        ("GET", [id]) => show(local.by_number(id)),
        ("PATCH", [id]) => local.edit(id, body),
        ("DELETE", [id]) => local.remove(id),
        ("GET", [id, "assets"]) => local.by_number(id).and_then(|one| paged(asked, assets_of(&one.record).iter().map(|asset| local.asset_json(&one.record, asset)).collect(), None)),
        (method, _) => Ok(unknown(&format!("{method} repos/{{repo}}/releases/{}", crate::textfmt::cut(rest.last().unwrap_or(&""), 40)))),
    })
}

/// `github.com/OWNER/NAME/releases/download/TAG/FILE`, and with `latest` in the place of the tag.
pub fn found(local: &Local, tag: Option<&str>, name: &str) -> Provided {
    only_here(download(local, tag, name), NONE_HERE).unwrap_or_else(Provided::whole)
}

fn download(local: &Local, tag: Option<&str>, name: &str) -> Result<Provided, Answer> {
    let one = match tag {
        Some(tag) => local.by_tag(tag),
        None => local.latest(),
    }?;
    let asset = assets_of(&one.record).into_iter().find(|asset| asset["name"] == json!(name)).ok_or_else(missing)?;
    given(&one, &asset)
}

/// Where the answer for a file leads to.
pub fn file(local: &Local, parts: &[&str]) -> Option<Said> {
    let ["assets", id, _] = parts else { return None };
    Some(local.asset(id).and_then(|(one, asset)| given(&one, &asset)))
}

#[cfg(test)]
#[path = "github_releases_test.rs"]
mod tests;
