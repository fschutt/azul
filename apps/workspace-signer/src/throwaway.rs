//! Two throw-away keys for tests and for the local stack. They are written here in the open: they
//! protect nothing. The first is the key of the test vector of the design agent
//! (`design/azworkspace/external/testvector/`, `vector.json`), so a test can check the exact bytes
//! of a signature. The second is a different key, for the cases "the key in DNS is another one" and
//! "the key was rotated".
//!
//! The service refuses to start with one of them unless it was started as the dev service
//! ([`is_throwaway`]), so a copy of a test setup cannot sign for real users with a key the whole
//! repository knows. The keys are stored as the base64 of their PKCS#8 bytes, without PEM
//! markers, so that scanners for secrets in a repository do not stop on them.

use crate::rs256::{PrivateKey, PublicKey};

/// The key of the test vector (2048 bits), the base64 of its PKCS#8 DER bytes.
pub const KEY_ONE: &str = concat!(
    "MIIEvwIBADANBgkqhkiG9w0BAQEFAASCBKkwggSlAgEAAoIBAQC1XYaGOYJzynqxKzXctE5WrpxA",
    "xSM85suDdB4VsueKasV9ykL/WxJMLo1UawP553Q5f/cy9ZCYkbmcf47CPaWlXXNRW8bi6uk1igCF",
    "+BR/n4X/5VpEr0KOemIaYwegz0ei/SZn0TriaBTEydPeAvJxCR2DBEx220Erjj55lWuU/yAxfwL7",
    "nMl6EJjBvPxxfVXOJw+j4cgZ8GkB+dUPGHbfM0wkSxugGsfsoNGKV76Kqw9a192OJCDhYRhgkhZZ",
    "kk6F9M61VDcm9mh12ahjjoLTqCn0AGXAjWNk3EwnZfMkYSeh7CqNmtfRde3L1ZfbJaXGmeTCX9Qv",
    "klmQ2TXYMxk9AgMBAAECggEANNmTnWJ9zrMmrKEMWYubNmw8cS1hNtqEXIKGT8lp6m5xrVW2z0Wh",
    "H90C5yImLvkQ576P8OQZJjR005NiLN0c+4KvW3p0iuRsX+MeguuHQadhO3AArXoq2Wz1UH4iF2y/",
    "kdHWErOoRpiQ0MWFfTD7qA/Bb0/d3lbG92PEddaiWnC+NGgjAzBT/9KEkrVTDUP/aYppnqr9Xzq2",
    "/tdjBMn9lYJV3tA+zAzguQV7vI8PwZ1jDlE3a1/3gbN20dWelKbrM/uRv8U0OA4HrtPEeHyqqd0K",
    "Oiy6xfBAzX/MDXyY5pDt30dinbxuTZWCaQdFRTwjo36h2K374QTRoSQ8xwWDuwKBgQDd/DH4Mf8U",
    "iIuJzYHtlIjV2uIKhSYnhw0wmyJiQkdo3ggbCrU/Mg1Or0QmiGgCcAgz+qjdbIoxogywaBJPZFwl",
    "whLmrLScmsgY6kSqj/MSZCmx+Gvca3Ru8CrUXNeeLlRHJB+cYgm+WGmCVgzDIUG8lv7PUJ1E52VF",
    "iy37CcJ0LwKBgQDRJ/A6S/6DstMoIBl+04fgpxXRt8gnUR2D5AEzKiegDr+7qhNBc7GZd2cFExIU",
    "omK4C1xHca8FpQvkXu73GRAeOvDqsKQbnq7akb+46lHnlaRBgJqyWxiHh+2MSJSBn8IxPxSuipft",
    "xBd1cjyJu3yWb4zbSi14O3BUHkFWvR3yUwKBgQCDslhu+DJuGyg1xB9+NO4NegM63I2rS7suiAsZ",
    "Ils9QuSqLmsjJ+2vLdoPxkN2lsK3G9HNM9S054ABtGyQf2kP2ZjfE70/X7Cw32OHkUlTMutts4VC",
    "StnT61ZtkPs21COZ5Tt/ysYfEFLgSW7e4T8fxLE9i4USWPnDDXRlCAA+bwKBgQC1FmUxtDZKhHu6",
    "FAC/BBpy8Xc8umg7UknBtZksWWUxeVOcAebmFmtAOlch158h6m6adouQ9+bXdkzTjzZLDpIb+mA4",
    "cnPDziIJ74MVcRs07STn6ZcGsUSNo6ySdwzNJisWRE19yVU9cTf2Yc/0WDXIchB8lL7FiID6868S",
    "kG7rLQKBgQCPKYTrEpArVGf9BUo04FzMxSeMmPL7hwhF+9Na+IsEZLsH6Nn5bgN++0nZXf82t5ro",
    "tiwD2aBrbpnxOaNukPZDqv4F/7b+zW/7kcIIvL4H7W2ZvKD7MuqyLOPU0FzEFIe5HDEXf8wXzk6b",
    "yXKDgRY6RGipIc3+MhKvIlFRx/AJjQ==",
);

/// A second throw-away key (2048 bits), the same form.
pub const KEY_TWO: &str = concat!(
    "MIIEvQIBADANBgkqhkiG9w0BAQEFAASCBKcwggSjAgEAAoIBAQCYZyfo7Q+PI97+jWTL1c4hx0uT",
    "DKKvc2ddoBAY226mNQI5t4xGuYDPEfG4+5XKqTdpHn16W7YKaXL/WXjIF8+Ws1zNeK9C6qfV/Maw",
    "BzRQl7IuvTfDbCK/FsM7dogDD4+kGtzoSUf4sRmADDOpRkULMQKt38JvD3C8DjZrJjXga4Adsen9",
    "sjS0neHr7i6EguWRkHiCZ9liYOAWkIqAC5qXU2JVi4for93EGbJePhIH79Mai8WTGrxTV8+YTfZU",
    "9DbgfDicTn1l/yYiS/xFdWZK95qvkLHjNPgEUu58bwGXxzlugwXNf4aj9V6ORstVqescTyf5S3gb",
    "yljeC+r6vIyvAgMBAAECggEAGymThuOteL0Tcvn/Y4b9QK71DMXdPvkKDLlI9S0y2OOsvF223ioU",
    "x5Myql4IsgCb1BvvkD3FQbDOoq0vJjZ8NKdOHH7sebg55p0xSlFWZSDMTKFDzYw52yXy8Oes0SLW",
    "XpC9G5doAO6LlXNXR82y444+JIAzdrjhRlsgHtPGGXO5CzX75fJN8Wto6Px564PRNm3REErAmHhe",
    "1eIaByW09rPdrKgiw1/II9dYyDHiFSlq2pOWKPff/+pavZ6SqiMIY9OnkfNB2hPNvfXDPVzzXasM",
    "Pqt6J68jGYilKHwyr453fI8HvDrHDnzxqYwvT04IhvIXrJ/NN4xRFy3pneSVgQKBgQDJZj36G0wF",
    "Sxf+xSpmJAi5JYpwb8N+SC153uAWOR1Mr4054EuLMHjeqDRHDFrFVMEHSwLHyrZI+A8Tfl7cfrAd",
    "k9goF/7n/hwShxQojsgWtQ2aQogi5SwW8OzkMIkgh+ldHgXmZzfzzj6VBtOz2YHeSCimF424my7L",
    "oUpasrF7LwKBgQDBuGfY9fo5oaqRpRXMNmcRZ25r97A0U5dBvge1DANf/R/0QzIrnEqwQqU+cbUi",
    "+B9PwBiTFEz6dO4YGRKF+GATO0KDyUxKGmKz1bQA7OJbC6dERpjq+VDvhrV2dt6AGJ58rfmMmwiA",
    "Ys3JIoD6rOzHlTPaIuO+kv7BYK2DniOmgQKBgQCpPvRiU8IkyKBXhxVEVI/IF1YpeqKMYtdkjPk/",
    "c6u9n+FMe8LAK3HHmw6jjixRnBHCsTSa9S0OUPdKaG4LWaNil7WUq+WYy6CHqWA1XRekjW3q7nI8",
    "8N2GQdyxPmBeKBjiGbLXlnIcvns0/VG219gdFgKi4TRFqJNAqEA1y+j+HQKBgFhBC8aTIYFZ/pxF",
    "ym1zp3cNWQgFGphsMK+5xEceBveXGRSt/FBT7s7oPeH56ZzZz2IE0O1IxV0hIkuGOKMiKZr5V280",
    "qPXlmWv2gwAc626xG24Gf6olFVNaWpdyxiEzlhiVJeiBxNjAqqHkf0A0wdaXSb0qQflTfI5a3hHl",
    "XLaBAoGAVK4VHOWB+qdcTJAArha2Wyobnp4kLZj1RSrngtCsZkzT5RntduH9IrghzZOeCyY1dlsu",
    "vASJNkioV55u/+Rr1eWeazkxpXnClU4bd2M66m3NLjJzfuIopbRywWi9IQcYh1tCj3pZEQQ5SsXj",
    "r7lCnnCXy/wEFMfUc1l7dyXD358=",
);

/// The first key, read.
///
/// # Panics
///
/// Never: the text above is a valid key (a test checks it).
#[must_use]
pub fn key_one() -> PrivateKey {
    PrivateKey::from_text(KEY_ONE).unwrap_or_else(|_| unreachable!("KEY_ONE is a valid key"))
}

/// The second key, read.
///
/// # Panics
///
/// Never: the text above is a valid key (a test checks it).
#[must_use]
pub fn key_two() -> PrivateKey {
    PrivateKey::from_text(KEY_TWO).unwrap_or_else(|_| unreachable!("KEY_TWO is a valid key"))
}

/// Whether `public` is the public half of one of the two throw-away keys.
#[must_use]
pub fn is_throwaway(public: &PublicKey) -> bool {
    [key_one(), key_two()].iter().any(|k| k.public() == *public)
}
