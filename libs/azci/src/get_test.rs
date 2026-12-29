use super::*;
use crate::scratch::Scratch;

/// `azci get CODE report.txt` in a checkout that holds the link `report.txt -> ~/.zshrc`.
#[cfg(unix)]
#[test]
fn a_file_of_a_job_takes_the_place_of_a_link_and_is_not_written_through_it() {
    let base = Scratch::new(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target").join(format!("azci-get-{}", std::process::id())));
    let here = base.join("here");
    fs::create_dir_all(&here).unwrap();
    let store = Store::open_at(base.join("store")).unwrap();
    let job = store.create(&Spec::default()).unwrap();
    fs::write(job.work().join("report.txt"), "of the job").unwrap();
    let theirs = base.join("theirs.txt");
    for (to, place) in [(here.display().to_string(), here.join("report.txt")), (here.join("named.txt").display().to_string(), here.join("named.txt"))] {
        fs::write(&theirs, "theirs").unwrap();
        std::os::unix::fs::symlink(&theirs, &place).unwrap();
        get(&store, &[job.code.to_string(), "report.txt".to_string(), to]).unwrap();
        assert_eq!(fs::read_to_string(&theirs).unwrap(), "theirs", "the file was written through the link");
        assert_eq!(fs::read_to_string(&place).unwrap(), "of the job");
        assert!(!fs::symlink_metadata(&place).unwrap().file_type().is_symlink());
    }
}
