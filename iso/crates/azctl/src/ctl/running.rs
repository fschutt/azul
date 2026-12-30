//! Which releases our servers run, for a step that would harm a server whose release it does not know: the clean-up of old images, and
//! a new list of approvers, which every running server has to accept.
//!
//! Example: server 9 runs v40, and the clean-up is about to delete the files of v40. Somebody deleted the row of server 9, or its last
//! report, so that nobody is reminded of v40. The step stops and names server 9.
//!
//! The servers stand in `ctl`, what each of them says in `tele`, and the images in `rel`. These are databases of their own, so there is a
//! question to each of them.

use std::collections::{BTreeMap, BTreeSet};

use azlin_proto::image::ImageManifest;

use super::control::Ctl;
use super::out;
use super::words::Said;

/// The releases that our servers run and those that they are told to run.
///
/// An old word counts here: a server that is off since yesterday starts again with the release of yesterday.
///
/// # Errors
/// The row of a server of ours is gone or changed, or a server did not say which release it runs.
pub async fn releases(ctl: &Ctl) -> anyhow::Result<BTreeSet<String>> {
    let servers = ctl.all_nodes(None).await?;
    let said = ctl.words_of(servers).await?;
    in_use(&said).map_err(|why| out::err(out::REFUSED, why))
}

fn in_use(said: &[Said]) -> Result<BTreeSet<String>, String> {
    let mut releases = BTreeSet::new();
    let mut unknown = Vec::new();
    for Said { node, word } in said {
        releases.extend(node.desired_release.clone());
        match word {
            Ok(word) => {
                releases.insert(word.facts().release.clone());
            }
            Err(why) => unknown.push(format!("{} ({why})", node.name)),
        }
    }
    if unknown.is_empty() {
        return Ok(releases);
    }
    Err(format!(
        "nobody knows which release these servers run: {}. They have to report first; one that is gone for good goes with `azctl node replace`",
        unknown.join(", ")
    ))
}

/// An image in the control database, as this question needs it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Image {
    slug: String,
    version: String,
    state: ImageState,
    manifest: String,
}

/// Where an image is on its way.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ImageState {
    /// It may go live any day.
    Waiting,
    Active {
        at: i64,
    },
    Retired,
}

impl ImageState {
    fn read(state: &str, activated_at: Option<i64>) -> Result<ImageState, String> {
        match state {
            "uploaded" | "verified" => Ok(ImageState::Waiting),
            "active" => Ok(ImageState::Active {
                at: activated_at.unwrap_or(0),
            }),
            "retired" => Ok(ImageState::Retired),
            other => Err(format!("an image cannot be {other:?}")),
        }
    }
}

/// The manifests of the images that count when the list of approvers changes: what servers run and are told to run, whatever became of
/// the image since, what waits to go live, and the newest live one of each line. An older live image that no server runs does not
/// count.
///
/// # Errors
/// As [`releases`], or a manifest that cannot be read.
pub async fn manifests_in_use(ctl: &Ctl) -> anyhow::Result<Vec<ImageManifest>> {
    let releases = releases(ctl).await?;
    let sql = "select image_slug, version, state, activated_at, manifest from images";
    let mut images = Vec::new();
    for r in ctl.client.query(sql, vec![]).await?.iter() {
        let state = ImageState::read(&r.text("state")?, r.opt_int("activated_at")?);
        images.push(Image {
            slug: r.text("image_slug")?,
            version: r.text("version")?,
            state: state.map_err(anyhow::Error::msg)?,
            manifest: r.text("manifest")?,
        });
    }
    counting(&images, &releases)
        .into_iter()
        .map(|i| ImageManifest::parse(i.manifest.as_bytes()).map_err(anyhow::Error::msg))
        .collect()
}

/// The images of `images` that count, with `releases` on the servers.
fn counting<'a>(images: &'a [Image], releases: &BTreeSet<String>) -> Vec<&'a Image> {
    let mut newest: BTreeMap<&str, i64> = BTreeMap::new();
    for image in images {
        if let ImageState::Active { at } = image.state {
            let last = newest.entry(&image.slug).or_insert(at);
            *last = at.max(*last);
        }
    }
    images
        .iter()
        .filter(|i| {
            releases.contains(&i.version)
                || match i.state {
                    ImageState::Waiting => true,
                    ImageState::Active { at } => newest.get(i.slug.as_str()) == Some(&at),
                    ImageState::Retired => false,
                }
        })
        .collect()
}

#[cfg(test)]
#[path = "running_tests.rs"]
mod tests;
