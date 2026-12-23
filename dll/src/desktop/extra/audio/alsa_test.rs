use super::*;

#[test]
fn a_name_is_one_quoted_word_of_the_configuration_or_none() {
    let [pulse, pipewire] = named_configs("alsa_input.usb-Blue_Yeti-00.analog-stereo").expect("a name of the sound server");
    assert_eq!(pulse, "pcm.azul { type pulse device \"alsa_input.usb-Blue_Yeti-00.analog-stereo\" }\n");
    assert!(pipewire.contains("capture_node \"alsa_input.usb-Blue_Yeti-00.analog-stereo\""));
    for bad in ["", "a\" } pcm.default { type null", "back\\slash", "two\nlines"] {
        assert_eq!(named_configs(bad), None, "{bad:?}");
    }
    assert_eq!(named_configs(&"x".repeat(513)), None);
}

#[test]
fn a_device_that_is_gone_ends_where_the_default_one_does() {
    // On a computer without sound both fail with the same reason; on one with sound both open.
    let (gone, own) = (AlsaPcm::open(48_000, 1, "no such device"), AlsaPcm::open(48_000, 1, ""));
    assert_eq!(gone.is_ok(), own.is_ok());
    assert_eq!(gone.err(), own.err());
}
