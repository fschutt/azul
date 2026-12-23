use super::*;

#[test]
fn the_free_memory_is_read_from_the_words_of_the_system() {
    assert_eq!(available("MemTotal:       16352256 kB\nMemFree:  1 kB\nMemAvailable:    2097152 kB\n"), Some(2048));
    assert_eq!(available("MemTotal: 1 kB\n"), None);
    let stat = "anon 1073741824\nfile 900000000\nkernel 0\nshmem 0\nanon_thp 5\n";
    assert_eq!(left("2147483648\n", stat), Some(1024), "the files of the system do not count");
    assert_eq!(left("max\n", stat), None);
    assert_eq!(left("1\n", stat), Some(0));
}
