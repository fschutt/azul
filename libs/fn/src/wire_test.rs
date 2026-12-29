use super::*;
use crate::variable;

/// The output of a program, kept for the test.
#[derive(Clone, Default)]
struct Kept(Arc<Mutex<Vec<u8>>>);

impl Write for Kept {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn frame(kind: u8, body: &[u8]) -> Vec<u8> {
    [&[kind][..], &u32::try_from(body.len()).unwrap().to_be_bytes(), body].concat()
}

/// The first frame as the runner sends it to the program of a site.
fn init() -> Vec<u8> {
    let functions = json!({ "checkout.begin": { "function": "checkout_begin" }, "checkout.paid": { "function": "paid" } });
    frame(b'I', json!({ "site": "shop.test", "version": 3, "functions": functions }).to_string().as_bytes())
}

/// Runs a program over these frames and gives the ones that it wrote after its beginning.
fn run(frames: &[Vec<u8>], handler: impl FnOnce(&Call) -> Result<Value, Wrong>) -> (io::Result<()>, Vec<(char, Vec<u8>)>) {
    let kept = Kept::default();
    let answers = Mutex::new(Answers { out: Box::new(kept.clone()), stand: Stand::NoCall });
    let result = serve_on(&mut frames.concat().as_slice(), &answers, handler);
    let bytes = kept.0.lock().unwrap().clone();
    let start = [MAGIC, &frame(b'R', b"")].concat();
    let mut rest = bytes.strip_prefix(start.as_slice()).expect("the program says that it is ready");
    let mut came = Vec::new();
    while !rest.is_empty() {
        let length = u32::from_be_bytes(rest[1..5].try_into().unwrap()) as usize;
        came.push((char::from(rest[0]), rest[5..5 + length].to_vec()));
        rest = &rest[5 + length..];
    }
    (result, came)
}

/// The one answer to a call of a page.
fn answer(handler: impl FnOnce(&Call) -> Result<Value, Wrong>) -> (char, Value) {
    let call = json!({ "name": "checkout.begin", "input": { "cart": "c1" }, "identity": { "sub": "u7" }, "time_ms": 1000, "memory_bytes": 1, "env": { "PAY_KEY": "sk-1" } });
    let (result, came) = run(&[init(), frame(b'C', call.to_string().as_bytes())], handler);
    result.unwrap();
    let [(kind, body)] = came.as_slice() else { panic!("{came:?}") };
    (*kind, serde_json::from_slice(body).unwrap())
}

#[test]
fn a_call_comes_with_its_fields_its_function_and_its_variables() {
    let seen = answer(|call| {
        assert!(call.hook.is_none());
        Ok(json!({ "function": call.function, "name": call.name, "cart": call.input["cart"], "who": call.identity["sub"], "site": call.site, "version": call.version, "key": variable!(call, "PAY_KEY")? }))
    });
    assert_eq!(seen, ('A', json!({ "function": "checkout_begin", "name": "checkout.begin", "cart": "c1", "who": "u7", "site": "shop.test", "version": 3, "key": "sk-1" })));
}

#[test]
fn an_answer_has_fields_with_names() {
    assert_eq!(answer(|_| Ok(Value::Null)), ('A', json!({})));
    for value in [json!(42), json!("x"), json!(false)] {
        assert_eq!(answer(|_| Ok(value.clone())), ('A', json!({ "value": value })));
    }
    let (kind, error) = answer(|_| Ok(json!([1, 2])));
    assert!(kind == 'E' && error["message"].as_str().unwrap().contains("not with a list"), "{error}");
}

#[test]
fn a_no_is_for_the_visitor_and_an_error_for_the_log() {
    assert_eq!(answer(|_| Err(Refused("The cart is empty.".to_string()))), ('N', json!({ "message": "The cart is empty." })));
    assert_eq!(answer(|_| Err(Failed("no luck".to_string()))), ('E', json!({ "message": "no luck", "where": "" })));
    let (kind, error) = answer(|call| Err(call.no_such_function()));
    assert!(kind == 'E' && error["message"].as_str().unwrap().contains("checkout_begin"), "{error}");
}

/// The status, the type and the body with which a webhook answers, or its error.
fn hook(value: &Value) -> Result<(Value, Vec<u8>), String> {
    let body = b"{\"id\": 1.50}\r\n\0\xff";
    let call = json!({ "name": "checkout.paid", "input": {}, "identity": {}, "hook": { "headers": { "X-Signature": "abc" } }, "env": {} });
    let (result, came) = run(&[init(), frame(b'C', call.to_string().as_bytes()), frame(b'B', body)], |call| {
        let hook = call.hook.as_ref().unwrap();
        assert_eq!((hook.body.as_slice(), hook.header("x-signature"), hook.header("X-SIGNATURE"), hook.header("x-other")), (body.as_slice(), Some("abc"), Some("abc"), None));
        Ok(value.clone())
    });
    result.unwrap();
    match came.as_slice() {
        [('A', head), ('B', body)] => Ok((serde_json::from_slice(head).unwrap(), body.clone())),
        [('E', error)] => Err(String::from_utf8(error.clone()).unwrap()),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_webhook_gets_the_raw_bytes_and_answers_with_a_status_and_a_text() {
    let whole = |status: u64, kind: &str, body: &str| Ok((json!({ "status": status, "type": kind }), body.as_bytes().to_vec()));
    assert_eq!(hook(&Value::Null), whole(204, TEXT, ""));
    assert_eq!(hook(&json!(202)), whole(202, TEXT, ""));
    assert_eq!(hook(&json!("thanks")), whole(200, TEXT, "thanks"));
    assert_eq!(hook(&json!({ "status": 400, "type": "text/html", "body": "<p>no" })), whole(400, "text/html", "<p>no"));
    for wrong in [json!(99), json!(true), json!(["x"]), json!({ "status": "200" }), json!({ "body": 1 }), json!({ "code": 200 })] {
        assert!(hook(&wrong).is_err(), "{wrong}");
    }
}

#[test]
fn a_runner_that_is_gone_ends_the_program_and_another_frame_is_an_error() {
    let never = |_: &Call| -> Result<Value, Wrong> { panic!("there is no call") };
    let kind = |frames: &[Vec<u8>]| run(frames, never).0.unwrap_err().kind();
    assert_eq!(kind(&[init()]), io::ErrorKind::UnexpectedEof);
    // Half a frame, and a length that promises more than comes.
    assert_eq!(kind(&[init(), b"C\0\0".to_vec()]), io::ErrorKind::UnexpectedEof);
    assert_eq!(kind(&[init(), b"C\xff\xff\xff\xff{}".to_vec()]), io::ErrorKind::UnexpectedEof);
    assert_eq!(kind(&[init(), frame(b'B', b"{}")]), io::ErrorKind::InvalidData);
}
