//! A component sends through its declared datagram sender from `register`, a
//! callback and `tick`, on a real executor (the `metadata` backend, which
//! needs no transport), and the datagrams arrive at a host socket.

use std::{
    net::UdpSocket,
    sync::{Mutex, MutexGuard, OnceLock, PoisonError},
    time::{Duration, Instant},
};

use nros::{
    Callback, CallbackCtx, Component, DatagramSenderRow, DeclarativeNode, ExecutableNode,
    NodeContext, NodeOptions, NodeResult, TickCtx, TimerDuration,
};

// The posix C port DEFINES the `nros_platform_*` symbols; naming the crate is
// what links it.
extern crate nros_platform_cffi as _;

struct Gateway;

impl Component for Gateway {
    const NAME: &'static str = "datagram_gateway";
    const ENTITY_BOUNDS: nros::EntityBounds = nros::EntityBounds::exact(0, 0, 0, 0, 0);

    fn register(context: &mut NodeContext<'_>) -> NodeResult<()> {
        // No node yet, so no sender.
        assert!(context.datagram_sender("panel").is_none());
        let mut node = context.create_node(NodeOptions::new("gateway"))?;
        node.create_timer_for_callback_name("on_timer", TimerDuration::from_millis(1))?;
        assert!(context.datagram_sender("undeclared").is_none());
        // Declared for another node only.
        assert!(context.datagram_sender("elsewhere").is_none());
        let tx = context.datagram_sender("panel").expect("declared");
        tx.send(b"register").expect("sent");
        Ok(())
    }
}

#[derive(Default)]
struct State {
    called: bool,
    ticked: bool,
}

impl ExecutableNode for Gateway {
    type State = State;

    fn init() -> State {
        State::default()
    }

    fn on_callback(state: &mut State, _callback: Callback<'_>, ctx: &mut CallbackCtx<'_>) {
        if !core::mem::replace(&mut state.called, true) {
            assert!(ctx.datagram_sender("elsewhere").is_none());
            let tx = ctx.datagram_sender("panel").expect("declared");
            tx.send(b"callback").expect("sent");
        }
    }

    fn tick(state: &mut State, ctx: &mut TickCtx<'_>) {
        if !core::mem::replace(&mut state.ticked, true) {
            let tx = ctx.datagram_sender("panel").expect("declared");
            tx.send(b"tick").expect("sent");
        }
    }
}

nros::node!(Gateway);

/// The receiver the installed table sends to. One table per process, and one
/// test at a time on it (the recorder behind the backend is process-global
/// too).
fn receiver() -> MutexGuard<'static, UdpSocket> {
    static SOCKET: OnceLock<Mutex<UdpSocket>> = OnceLock::new();
    SOCKET
        .get_or_init(|| {
            let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let port = socket.local_addr().unwrap().port();
            let row = |node, name| DatagramSenderRow {
                node,
                name,
                max_payload: 64,
                address: [127, 0, 0, 1],
                port,
            };
            let rows = vec![row("gateway", "panel"), row("logger", "elsewhere")].leak();
            nros::install_datagram_senders(rows, nros::DatagramUdpOps::PLATFORM)
                .expect("the posix port sends");
            Mutex::new(socket)
        })
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
}

fn metadata_executor() -> nros::Executor<'static> {
    let _ = nros_rmw_metadata::nros_rmw_metadata_register();
    let config = nros::ExecutorConfig::new("").rmw("metadata");
    nros::Executor::open(&config).expect("the metadata backend must open")
}

/// Spin until the three datagrams of one component have arrived.
fn spin_and_expect(runtime: &mut nros::__macro::ExecutorNodeRuntime, socket: &UdpSocket) {
    socket.set_nonblocking(true).unwrap();
    let mut got: Vec<Vec<u8>> = Vec::new();
    let mut buf = [0u8; 64];
    let deadline = Instant::now() + Duration::from_secs(5);
    while got.len() < 3 && Instant::now() < deadline {
        runtime.spin_once(Duration::from_millis(2)).unwrap();
        while let Ok(n) = socket.recv(&mut buf) {
            got.push(buf[..n].to_vec());
        }
    }
    socket.set_nonblocking(false).unwrap();
    got.sort();
    assert_eq!(got, [&b"callback"[..], b"register", b"tick"]);
}

/// The dynamic registration path.
#[test]
fn a_registered_component_sends_from_register_callback_and_tick() {
    let socket = receiver();
    let mut runtime = nros::__macro::ExecutorNodeRuntime::from_executor(metadata_executor());
    runtime.register_node::<Gateway>().expect("registers");
    spin_and_expect(&mut runtime, &socket);
}

/// The installed (`nros::node!`) path, whose component state is placed in
/// static storage.
#[test]
fn an_installed_component_sends_from_register_callback_and_tick() {
    let socket = receiver();
    let mut runtime = nros::__macro::ExecutorNodeRuntime::from_executor(metadata_executor());
    {
        let mut ctx = nros_platform::RuntimeCtx::with_runtime(&mut runtime);
        register(&mut ctx).expect("installs");
    }
    spin_and_expect(&mut runtime, &socket);
}
