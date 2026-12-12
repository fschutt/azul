#![cfg(not(target_family = "wasm"))]

use wasmer::{Engine, Instance, Memory, MemoryType, Module, Store, TypedFunction, imports};
use wasmer_wasix::{WasiEnv, wasmer_wasix_types::wasi::ExitCode};

const WAIT: &str = r#"
(module
    (import "env" "memory" (memory 1 1 shared))
    (func (export "wait") (param i64) (result i32)
        (memory.atomic.wait32 (i32.const 0) (i32.const 0) (local.get 0))))
"#;

/// Result of an atomic wait that ran into its timeout.
const TIMED_OUT: i32 = 2;
const ONE_MILLISECOND: i64 = 1_000_000;

struct Guest {
    engine: Engine,
    store: Store,
    memory: Memory,
    wait: TypedFunction<i64, i32>,
}

impl Guest {
    fn new() -> Self {
        let engine = Engine::default();
        let mut store = Store::new(engine.clone());
        let memory = Memory::new(&mut store, MemoryType::new(1, Some(1), true)).unwrap();
        let module = Module::new(&store, WAIT).unwrap();
        let instance = Instance::new(
            &mut store,
            &module,
            &imports! { "env" => { "memory" => memory.clone() } },
        )
        .unwrap();
        let wait = instance.exports.get_typed_function(&store, "wait").unwrap();
        Guest {
            engine,
            store,
            memory,
            wait,
        }
    }

    fn env(&self) -> WasiEnv {
        WasiEnv::builder("exit-atomics")
            .engine(self.engine.clone())
            .build()
            .unwrap()
    }

    fn wait_for_a_millisecond(&mut self) -> Result<i32, wasmer::RuntimeError> {
        self.wait.call(&mut self.store, ONE_MILLISECOND)
    }
}

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap()
}

#[test]
fn exit_fails_the_atomic_waits_on_the_memory_of_the_process() {
    let runtime = runtime();
    let _guard = runtime.enter();
    let mut guest = Guest::new();
    let env = guest.env();
    env.process
        .register_memory(guest.memory.as_shared(&guest.store).unwrap());

    assert_eq!(guest.wait_for_a_millisecond().unwrap(), TIMED_OUT);

    env.blocking_on_exit(Some(ExitCode::from(0)));

    assert!(guest.wait_for_a_millisecond().is_err());
}

#[test]
fn exit_leaves_the_memory_of_the_parent_of_a_vfork_child_alone() {
    let runtime = runtime();
    let _guard = runtime.enter();
    let mut guest = Guest::new();
    let env = guest.env();
    env.process
        .inherit_memory(guest.memory.as_shared(&guest.store).unwrap());

    env.blocking_on_exit(Some(ExitCode::from(0)));

    assert_eq!(guest.wait_for_a_millisecond().unwrap(), TIMED_OUT);
}

#[test]
fn exit_fails_the_waits_once_a_vfork_child_has_a_memory_of_its_own() {
    let runtime = runtime();
    let _guard = runtime.enter();
    let mut guest = Guest::new();
    let env = guest.env();
    env.process
        .inherit_memory(guest.memory.as_shared(&guest.store).unwrap());
    env.process
        .register_memory(guest.memory.as_shared(&guest.store).unwrap());

    env.blocking_on_exit(Some(ExitCode::from(0)));

    assert!(guest.wait_for_a_millisecond().is_err());
}
