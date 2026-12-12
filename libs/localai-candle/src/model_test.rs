use candle_core::Tensor;

use crate::{
    model::{block_causal_mask, causal_mask_for_tests, Config, KvCache, Qwen3, LAYER_STAGES},
    testmodel::{tiny_gguf, tiny_model, HEAD_DIM, N_EMBD, N_HEAD, N_KV, N_LAYER, VOCAB},
};

fn ids(n: usize, seed: usize) -> Vec<u32> {
    (0..n).map(|i| ((i * 37 + seed * 11 + 5) % 290) as u32).collect()
}

fn max_diff(a: &[f32], b: &[f32]) -> f32 {
    assert_eq!(a.len(), b.len());
    a.iter().zip(b).map(|(x, y)| (x - y).abs()).fold(0.0, f32::max)
}

fn last_logits(m: &Qwen3, tokens: &[u32], steps: &[usize]) -> Vec<f32> {
    let mut cache = KvCache::new(m.config(), tokens.len() + 4, m.device()).unwrap();
    let mut at = 0;
    let mut hidden = None;
    for s in steps {
        hidden = Some(m.forward_chunk(&tokens[at..at + s], &mut cache).unwrap());
        at += s;
    }
    assert_eq!(at, tokens.len());
    assert_eq!(cache.len(), tokens.len());
    m.logits_last(&hidden.unwrap()).unwrap()
}

#[test]
fn the_architecture_is_read_from_the_metadata() {
    let mut cursor = std::io::Cursor::new(tiny_gguf(1));
    let content = candle_core::quantized::gguf_file::Content::read(&mut cursor).unwrap();
    let cfg = Config::from_gguf(&content).unwrap();
    assert_eq!((cfg.n_layer, cfg.n_embd, cfg.n_head, cfg.n_kv_head, cfg.head_dim, cfg.vocab), (N_LAYER, N_EMBD, N_HEAD, N_KV, HEAD_DIM, VOCAB));
    assert_eq!(cfg.n_ctx_train, 512);
    assert_eq!(cfg.kv_floats_per_token(), 2 * N_LAYER * N_KV * HEAD_DIM);
}

#[test]
fn a_file_of_another_architecture_is_refused() {
    let mut bytes = tiny_gguf(1);
    // "qwen3" in the metadata becomes "qwen2": the first architecture string is the first occurrence
    let at = bytes.windows(5).position(|w| w == b"qwen3").expect("the architecture string");
    bytes[at + 4] = b'2';
    let mut cursor = std::io::Cursor::new(bytes);
    let content = candle_core::quantized::gguf_file::Content::read(&mut cursor).unwrap();
    assert!(Config::from_gguf(&content).is_err());
}

#[test]
fn the_same_weights_give_the_same_logits() {
    let a = tiny_model(7);
    let b = tiny_model(7);
    let tokens = ids(20, 1);
    assert_eq!(last_logits(&a, &tokens, &[20]), last_logits(&b, &tokens, &[20]));
    let other = tiny_model(8);
    assert_ne!(last_logits(&a, &tokens, &[20]), last_logits(&other, &tokens, &[20]));
}

#[test]
fn reading_in_steps_gives_what_reading_at_once_gives() {
    let m = tiny_model(3);
    let tokens = ids(41, 2);
    let once = last_logits(&m, &tokens, &[41]);
    let steps = last_logits(&m, &tokens, &[17, 1, 22, 1]);
    let singles = last_logits(&m, &tokens, &vec![1; 41]);
    assert_eq!(once.len(), VOCAB);
    assert!(max_diff(&once, &steps) < 2e-3, "{}", max_diff(&once, &steps));
    assert!(max_diff(&once, &singles) < 2e-3, "{}", max_diff(&once, &singles));
}

#[test]
fn the_logits_depend_on_the_whole_context() {
    let m = tiny_model(3);
    let a = ids(30, 1);
    let mut b = a.clone();
    b[3] = (b[3] + 1) % 290;
    assert!(max_diff(&last_logits(&m, &a, &[30]), &last_logits(&m, &b, &[30])) > 1e-4, "the first tokens do not matter");
}

#[test]
fn the_packed_form_with_a_causal_mask_is_the_cached_form() {
    let m = tiny_model(5);
    let tokens = ids(24, 3);
    let positions: Vec<usize> = (0..24).collect();
    let mask = causal_mask_for_tests(24, 0, m.device()).unwrap();
    let packed = m.forward_packed(&tokens, &positions, &mask).unwrap();
    let from_packed = m.logits_last(&packed).unwrap();
    assert!(max_diff(&from_packed, &last_logits(&m, &tokens, &[24])) < 2e-3);
}

#[test]
fn a_question_in_the_packed_form_sees_the_state_and_itself_only() {
    // the state is 10 tokens; question 1 has 5, question 2 has 6; each question's positions continue the state's
    let m = tiny_model(9);
    let state = ids(10, 4);
    let q1 = ids(5, 5);
    let q2 = ids(6, 6);
    let mut all = state.clone();
    all.extend(&q1);
    all.extend(&q2);
    let mut segments = vec![0usize; 10];
    segments.extend(vec![1usize; 5]);
    segments.extend(vec![2usize; 6]);
    let mut positions: Vec<usize> = (0..10).collect();
    positions.extend(10..15);
    positions.extend(10..16);
    let mask = block_causal_mask(&segments, m.device()).unwrap();
    let packed: Vec<Vec<f32>> = m.forward_packed(&all, &positions, &mask).unwrap().squeeze(0).unwrap().to_vec2().unwrap();
    // the same question alone, after the state, as one causal row
    for (first, branch) in [(10usize, &q1), (15usize, &q2)] {
        let mut row = state.clone();
        row.extend(branch.iter());
        let mut cache = KvCache::new(m.config(), row.len(), m.device()).unwrap();
        let hidden: Vec<Vec<f32>> = m.forward_chunk(&row, &mut cache).unwrap().squeeze(0).unwrap().to_vec2().unwrap();
        for (i, want) in hidden[10..].iter().enumerate() {
            assert!(max_diff(&packed[first + i], want) < 2e-3, "token {i} of the question at {first}: {}", max_diff(&packed[first + i], want));
        }
    }
    // and the two questions do not see each other: changing question 1 leaves question 2's rows as they were
    let mut other = all.clone();
    other[10] = (other[10] + 7) % 290;
    let changed: Vec<Vec<f32>> = m.forward_packed(&other, &positions, &mask).unwrap().squeeze(0).unwrap().to_vec2().unwrap();
    for i in 15..21 {
        assert!(max_diff(&packed[i], &changed[i]) < 1e-5, "row {i} saw the other question");
    }
    assert!(max_diff(&packed[10], &changed[10]) > 1e-4);
}

#[test]
fn a_full_cache_and_an_empty_read_are_errors_not_panics() {
    let m = tiny_model(3);
    let mut cache = KvCache::new(m.config(), 4, m.device()).unwrap();
    assert!(m.forward_chunk(&[], &mut cache).is_err());
    assert!(m.forward_chunk(&ids(5, 1), &mut cache).is_err());
    assert!(m.forward_chunk(&ids(4, 1), &mut cache).is_ok());
    assert!(m.forward_chunk(&[1], &mut cache).is_err());
    assert_eq!((cache.len(), cache.capacity(), cache.is_empty()), (4, 4, false));
    let mask = Tensor::zeros((2, 2), candle_core::DType::F32, m.device()).unwrap();
    assert!(m.forward_packed(&[1, 2], &[0], &mask).is_err());
}

#[test]
fn the_mask_lets_a_token_see_the_state_and_its_own_segment_only() {
    let mask = block_causal_mask(&[0, 0, 1, 1, 2], &candle_core::Device::Cpu).unwrap().to_vec2::<f32>().unwrap();
    let sees = |i: usize, j: usize| mask[i][j] == 0.0;
    assert!(sees(0, 0) && !sees(0, 1));
    assert!(sees(1, 0) && sees(1, 1));
    assert!(sees(2, 0) && sees(2, 1) && sees(2, 2) && !sees(2, 3));
    assert!(sees(3, 2) && sees(3, 3) && sees(3, 0));
    assert!(sees(4, 0) && sees(4, 1) && !sees(4, 2) && !sees(4, 3) && sees(4, 4));
}

#[test]
fn the_trace_keeps_every_stage_and_ends_with_the_packed_result() {
    let m = tiny_model(5);
    let tokens = ids(12, 2);
    let positions: Vec<usize> = (0..12).collect();
    let mask = causal_mask_for_tests(12, 0, m.device()).unwrap();
    let stages = m.forward_packed_trace(&tokens, &positions, &mask).unwrap();
    assert_eq!(stages.len(), N_LAYER + 2);
    assert!(stages.iter().all(|s| s.dims() == [1, 12, N_EMBD]));
    let packed: Vec<f32> = m.forward_packed(&tokens, &positions, &mask).unwrap().flatten_all().unwrap().to_vec1().unwrap();
    let last: Vec<f32> = stages[N_LAYER + 1].flatten_all().unwrap().to_vec1().unwrap();
    assert_eq!(packed, last);
    let first: Vec<f32> = stages[0].flatten_all().unwrap().to_vec1().unwrap();
    assert_ne!(first, last);
    assert!(m.forward_packed_trace(&tokens, &positions[..3], &mask).is_err());
}

#[test]
fn the_steps_of_a_layer_end_with_the_output_of_that_layer() {
    let m = tiny_model(6);
    let tokens = ids(10, 7);
    let positions: Vec<usize> = (0..10).collect();
    let mask = block_causal_mask(&[0, 0, 0, 0, 1, 1, 1, 2, 2, 2], m.device()).unwrap();
    let stages = m.forward_packed_trace(&tokens, &positions, &mask).unwrap();
    for layer in 0..N_LAYER {
        let steps = m.layer_trace(layer, &stages[layer], &positions, &mask).unwrap();
        assert_eq!(steps.len(), LAYER_STAGES.len());
        let out: Vec<f32> = steps[LAYER_STAGES.len() - 1].flatten_all().unwrap().to_vec1().unwrap();
        let expected: Vec<f32> = stages[layer + 1].flatten_all().unwrap().to_vec1().unwrap();
        assert!(max_diff(&out, &expected) < 1e-5, "layer {layer}");
    }
    assert_eq!(LAYER_STAGES[LAYER_STAGES.len() - 1], "out");
    assert!(m.layer_trace(N_LAYER, &stages[0], &positions, &mask).is_err());
    assert!(m.layer_trace(0, &stages[0], &positions[..4], &mask).is_err());
}
