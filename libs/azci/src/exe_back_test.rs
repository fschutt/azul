use std::path::PathBuf;

use super::*;
use crate::{scratch::Scratch, step_read::tests::{has_the_key, OF_THE_PERSON}};

/// A job with two files that came, and a folder of azci beside it.
fn job(name: &str) -> (Scratch, PathBuf, PathBuf, Came) {
    let top = std::env::temp_dir().join(format!("azci-exe-back-{name}-{}", std::process::id()));
    let (job, node) = (top.join("job"), top.join("node"));
    fs::create_dir_all(job.join("work/data")).unwrap();
    fs::create_dir_all(job.join("own/tmp")).unwrap();
    fs::create_dir_all(&node).unwrap();
    fs::write(node.join("node.key"), OF_THE_PERSON).unwrap();
    fs::write(job.join("work/program"), "abc").unwrap();
    fs::write(job.join("work/data/in"), "abc").unwrap();
    let came = came(&job.join("work")).unwrap();
    (Scratch::new(top), job, node, came)
}

fn remove(job: &Path, name: &str) -> Result<(), String> {
    step_read::remove_below(job, name)
}

fn link(at: &Path, to: &Path) {
    #[cfg(unix)]
    std::os::unix::fs::symlink(to, at).unwrap();
    #[cfg(windows)]
    step_read::tests::junction(at, to);
}

#[test]
fn what_changed_goes_back_and_the_rest_is_gone() {
    let (_top, job, _, came) = job("changed");
    // as long as before, with other bytes
    fs::write(job.join("work/data/in"), "abd").unwrap();
    fs::create_dir_all(job.join("work/new/deep")).unwrap();
    fs::write(job.join("work/new/deep/out"), "made").unwrap();
    fs::write(job.join("own/tmp/large"), "x").unwrap();
    let back = take(&job, &job.join("work"), &came, 1, 10).unwrap();
    assert_eq!((back.files.iter().map(String::as_str).collect::<Vec<_>>(), back.sentence()), (vec!["data/in", "new/deep/out"], None));
    exchange(&job).unwrap();
    clean(&job, &remove).unwrap();
    assert_eq!(fs::read_to_string(job.join("work/new/deep/out")).unwrap(), "made");
    assert!(!job.join("work/program").exists() && !job.join("own").exists() && !job.join("spent").exists() && !job.join("back").exists());
}

#[test]
fn a_link_in_the_folder_of_the_job_brings_nothing_of_azci() {
    let (_top, job, node, came) = job("inner");
    link(&job.join("work/way"), &node);
    let back = take(&job, &job.join("work"), &came, 1, 10).unwrap();
    assert_eq!((back.files.len(), back.left_out.as_slice()), (0, ["way".to_string()].as_slice()));
    exchange(&job).unwrap();
    clean(&job, &remove).unwrap();
    assert!(!has_the_key(&job) && node.join("node.key").is_file());
}

#[test]
fn a_folder_that_became_a_link_itself_brings_nothing_of_azci_and_goes() {
    let (_top, job, node, came) = job("itself");
    remove(&job, "work").unwrap();
    link(&job.join("work"), &node);
    remove(&job, "own").unwrap();
    link(&job.join("own"), &node);
    assert!(take(&job, &job.join("work"), &came, 1, 10).unwrap_err().contains("is no folder"));
    exchange(&job).unwrap();
    clean(&job, &remove).unwrap();
    assert!(fs::read_dir(job.join("work")).unwrap().next().is_none());
    assert!(!has_the_key(&job) && node.join("node.key").is_file());
}

#[test]
fn too_much_does_not_go_back() {
    let (_top, job, _, came) = job("much");
    fs::write(job.join("work/one"), "1").unwrap();
    fs::write(job.join("work/two"), "2").unwrap();
    assert!(take(&job, &job.join("work"), &came, 1, 1).unwrap_err().contains("over 1 files"));
    assert!(take(&job, &job.join("work"), &came, 0, 10).unwrap_err().contains("too big"));
}
