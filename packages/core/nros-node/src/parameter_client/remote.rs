//! A client of one remote node's six parameter services.
//!
//! [`ParameterClient`] holds six service clients and ONE reply buffer of
//! [`PARAM_CLIENT_REPLY_BYTES`] bytes, which every service shares. A request is
//! written straight into that buffer and sent; a reply is taken into it and
//! read in place through the views of the parent module. A reply that does not
//! fit is refused with a log line naming the knob, never truncated.
//!
//! Non-blocking, as [`RawServiceClient`](crate::executor::handles::RawServiceClient)
//! is: send, let the executor spin, then take. One request per service may be
//! outstanding; a second send on the same service before its reply is taken is
//! refused, because the buffer would no longer hold the first request's reply.
//
// GitHub #7786 (RFC-0160 W4).

use core::mem::MaybeUninit;

use nros_rmw::{ClientTrait as _, QoSProfile, ServiceInfo, Session as _, TransportError};
use nros_serdes::{CdrWriter, SerError};

use super::{ValueRef, write_list_request, write_names_request, write_set_request};
use crate::{config::PARAM_CLIENT_REPLY_BYTES, executor::NodeError, session};

/// One of the six parameter services.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ParameterService {
    /// `~/get_parameters`
    Get,
    /// `~/get_parameter_types`
    GetTypes,
    /// `~/set_parameters`
    Set,
    /// `~/set_parameters_atomically`
    SetAtomically,
    /// `~/list_parameters`
    List,
    /// `~/describe_parameters`
    Describe,
}

impl ParameterService {
    /// Every service, in the order a [`ParameterClient`] holds them.
    pub const ALL: [Self; 6] = [
        Self::Get,
        Self::GetTypes,
        Self::Set,
        Self::SetAtomically,
        Self::List,
        Self::Describe,
    ];

    /// The service's name under the remote node, as ROS 2 spells it.
    pub const fn suffix(self) -> &'static str {
        match self {
            Self::Get => "get_parameters",
            Self::GetTypes => "get_parameter_types",
            Self::Set => "set_parameters",
            Self::SetAtomically => "set_parameters_atomically",
            Self::List => "list_parameters",
            Self::Describe => "describe_parameters",
        }
    }

    const fn index(self) -> usize {
        self as usize
    }
}

/// Why a parameter client call did not go out or did not come back.
#[derive(Debug)]
pub enum ParameterClientError {
    /// The request does not fit [`PARAM_CLIENT_REPLY_BYTES`].
    RequestTooLarge,
    /// The reply needed more than [`PARAM_CLIENT_REPLY_BYTES`]; `needed` is
    /// its size when the backend reports one.
    ReplyTooLarge {
        /// The reply's size, if known.
        needed: Option<usize>,
    },
    /// A request on this service is already waiting for its reply.
    Busy,
    /// The transport refused the send or the take.
    Transport(TransportError),
}

/// A client of one remote node's six parameter services.
pub struct ParameterClient {
    clients: [session::RmwServiceClient; 6],
    /// The sequence id each service's outstanding request was sent with.
    pending: [Option<i64>; 6],
    buf: [u8; PARAM_CLIENT_REPLY_BYTES],
}

impl ParameterClient {
    /// Send `GetParameters` for `names`. Returns the request's sequence id.
    pub fn send_get(&mut self, names: &[&str]) -> Result<i64, ParameterClientError> {
        self.send(ParameterService::Get, |w| write_names_request(w, names))
    }

    /// Send `GetParameterTypes` for `names`.
    pub fn send_get_types(&mut self, names: &[&str]) -> Result<i64, ParameterClientError> {
        self.send(ParameterService::GetTypes, |w| {
            write_names_request(w, names)
        })
    }

    /// Send `SetParameters`: each parameter is set on its own.
    pub fn send_set(
        &mut self,
        parameters: &[(&str, ValueRef<'_>)],
    ) -> Result<i64, ParameterClientError> {
        self.send(ParameterService::Set, |w| write_set_request(w, parameters))
    }

    /// Send `SetParametersAtomically`: all or none.
    pub fn send_set_atomically(
        &mut self,
        parameters: &[(&str, ValueRef<'_>)],
    ) -> Result<i64, ParameterClientError> {
        self.send(ParameterService::SetAtomically, |w| {
            write_set_request(w, parameters)
        })
    }

    /// Send `SetParameters` (`atomically` false) or `SetParametersAtomically`
    /// for `count` parameters written one at a time: `each(i, w)` writes the
    /// `i`-th with [`write_parameter`](super::write_parameter). For a caller
    /// that cannot hold every value at once, as [`send_set`](Self::send_set)
    /// needs them.
    pub fn send_set_each(
        &mut self,
        atomically: bool,
        count: usize,
        mut each: impl FnMut(usize, &mut CdrWriter<'_>) -> Result<(), SerError>,
    ) -> Result<i64, ParameterClientError> {
        let service = if atomically {
            ParameterService::SetAtomically
        } else {
            ParameterService::Set
        };
        self.send(service, |w| {
            w.write_sequence_len(count)?;
            for i in 0..count {
                each(i, w)?;
            }
            Ok(())
        })
    }

    /// Send `ListParameters` under `prefixes`, `depth` levels deep
    /// ([`DEPTH_RECURSIVE`](super::DEPTH_RECURSIVE) for all).
    pub fn send_list(
        &mut self,
        prefixes: &[&str],
        depth: u64,
    ) -> Result<i64, ParameterClientError> {
        self.send(ParameterService::List, |w| {
            write_list_request(w, prefixes, depth)
        })
    }

    /// Send `DescribeParameters` for `names`.
    pub fn send_describe(&mut self, names: &[&str]) -> Result<i64, ParameterClientError> {
        self.send(ParameterService::Describe, |w| {
            write_names_request(w, names)
        })
    }

    /// Whether a request on `service` waits for its reply.
    pub fn is_pending(&self, service: ParameterService) -> bool {
        self.pending[service.index()].is_some()
    }

    /// Take the reply to `service`'s outstanding request, if it has come.
    ///
    /// The bytes (encapsulation header included) borrow this client until the
    /// next call; read them with the reply views of the parent module. A reply
    /// to an older, abandoned request is dropped. Nothing outstanding is
    /// `Ok(None)`.
    pub fn try_take(
        &mut self,
        service: ParameterService,
    ) -> Result<Option<&[u8]>, ParameterClientError> {
        let i = service.index();
        let Some(want) = self.pending[i] else {
            return Ok(None);
        };
        loop {
            match self.clients[i].take_response_raw(&mut self.buf) {
                Ok(None) => return Ok(None),
                Ok(Some((len, seq))) => {
                    if seq != want && seq != nros_rmw::SEQUENCE_ID_UNKNOWN {
                        continue;
                    }
                    self.pending[i] = None;
                    return Ok(Some(&self.buf[..len]));
                }
                Err(TransportError::BufferTooSmall | TransportError::MessageTooLarge) => {
                    self.pending[i] = None;
                    let needed = self.clients[i].refused_response_len();
                    refuse_reply(service, needed);
                    return Err(ParameterClientError::ReplyTooLarge { needed });
                }
                Err(e) => return Err(ParameterClientError::Transport(e)),
            }
        }
    }

    /// Forget `service`'s outstanding request, so a new one may be sent. A
    /// late reply to it is dropped when it arrives.
    pub fn abandon(&mut self, service: ParameterService) {
        self.pending[service.index()] = None;
    }

    /// Whether the remote node's `service` is matched in the graph.
    pub fn service_is_ready(&self, service: ParameterService) -> Result<bool, NodeError> {
        self.clients[service.index()]
            .service_is_ready()
            .map_err(NodeError::Transport)
    }

    /// Whether all six of the remote node's services are matched.
    pub fn services_are_ready(&self) -> Result<bool, NodeError> {
        for s in ParameterService::ALL {
            if !self.service_is_ready(s)? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    fn send(
        &mut self,
        service: ParameterService,
        write: impl FnOnce(&mut CdrWriter<'_>) -> Result<(), SerError>,
    ) -> Result<i64, ParameterClientError> {
        let i = service.index();
        if self.pending[i].is_some() {
            return Err(ParameterClientError::Busy);
        }
        let len = {
            let mut w = CdrWriter::new_with_header(&mut self.buf)
                .map_err(|_| ParameterClientError::RequestTooLarge)?;
            write(&mut w).map_err(|_| ParameterClientError::RequestTooLarge)?;
            w.position()
        };
        let seq = self.clients[i]
            .send_request_raw(&self.buf[..len])
            .map_err(ParameterClientError::Transport)?;
        self.pending[i] = Some(seq);
        Ok(seq)
    }
}

fn refuse_reply(service: ParameterService, needed: Option<usize>) {
    match needed {
        Some(n) => nros_log::log_error!(
            nros_log::get_logger("nros"),
            "parameter client: the {} reply needs {} bytes and NROS_PARAMS_CLIENT_REPLY_BYTES is {}; raise it",
            service.suffix(),
            n,
            PARAM_CLIENT_REPLY_BYTES
        ),
        None => nros_log::log_error!(
            nros_log::get_logger("nros"),
            "parameter client: the {} reply is larger than NROS_PARAMS_CLIENT_REPLY_BYTES ({}); raise it",
            service.suffix(),
            PARAM_CLIENT_REPLY_BYTES
        ),
    }
}

/// The remote node's fully qualified name: `remote` when absolute, under
/// `namespace` when relative, and this node itself when empty.
pub(crate) fn remote_fqn(
    out: &mut heapless::String<256>,
    namespace: &str,
    own_name: &str,
    remote: &str,
) -> Result<(), NodeError> {
    let push = |out: &mut heapless::String<256>, s: &str| {
        out.push_str(s).map_err(|_| NodeError::NameTooLong)
    };
    if remote.starts_with('/') {
        return push(out, remote);
    }
    let ns = namespace.trim_end_matches('/');
    push(out, ns)?;
    push(out, "/")?;
    push(out, if remote.is_empty() { own_name } else { remote })
}

/// Create the six clients of [`ParameterClient`] on `session`, by value.
/// See [`create_in`].
pub(crate) fn create(
    session: &mut session::ConcreteSession,
    domain_id: u32,
    own_namespace: &str,
    own_name: &str,
    remote_fqn: &str,
) -> Result<ParameterClient, NodeError> {
    let mut slot = MaybeUninit::uninit();
    create_in(
        &mut slot,
        session,
        domain_id,
        own_namespace,
        own_name,
        remote_fqn,
    )?;
    // SAFETY: `create_in` returned Ok, so it initialised every field.
    Ok(unsafe { slot.assume_init() })
}

/// Create the six clients of [`ParameterClient`] on `session`, written
/// straight into `slot`.
///
/// Built as the server's services are: each type is registered first (a
/// backend that keys topics on a type descriptor refuses an unregistered one),
/// and each client gets the parameter-services QoS profile, fitted to what the
/// backend supports. Each counts against the image's client pool.
///
/// In place, one service client at a time, because the client is large: six
/// service clients and the reply buffer. Built as locals and moved in, they
/// overflowed a 96 KiB FreeRTOS application stack. On an error the clients
/// already made are dropped and `slot` is left uninitialised.
pub(crate) fn create_in(
    slot: &mut MaybeUninit<ParameterClient>,
    session: &mut session::ConcreteSession,
    domain_id: u32,
    own_namespace: &str,
    own_name: &str,
    remote_fqn: &str,
) -> Result<(), NodeError> {
    let p = slot.as_mut_ptr();
    // SAFETY: a field pointer into `slot`'s storage; nothing is read through it.
    let clients =
        unsafe { core::ptr::addr_of_mut!((*p).clients) }.cast::<session::RmwServiceClient>();
    for (i, service) in ParameterService::ALL.into_iter().enumerate() {
        match create_one(
            service,
            session,
            domain_id,
            own_namespace,
            own_name,
            remote_fqn,
        ) {
            // SAFETY: `i < 6`, the array's length; the element is uninitialised.
            Ok(c) => unsafe { clients.add(i).write(c) },
            Err(e) => {
                for made in 0..i {
                    // SAFETY: elements `0..i` were written above and are dropped once.
                    unsafe { core::ptr::drop_in_place(clients.add(made)) };
                }
                return Err(e);
            }
        }
    }
    // SAFETY: field pointers into `slot`'s storage, each written once.
    unsafe {
        core::ptr::addr_of_mut!((*p).pending).write([None; 6]);
        core::ptr::addr_of_mut!((*p).buf)
            .cast::<u8>()
            .write_bytes(0, PARAM_CLIENT_REPLY_BYTES);
    }
    Ok(())
}

fn create_one(
    service: ParameterService,
    session: &mut session::ConcreteSession,
    domain_id: u32,
    ns: &str,
    name: &str,
    fqn: &str,
) -> Result<session::RmwServiceClient, NodeError> {
    use nros_rcl_interfaces::srv::{
        DescribeParameters, GetParameterTypes, GetParameters, ListParameters, SetParameters,
        SetParametersAtomically,
    };
    match service {
        ParameterService::Get => {
            create_param_client::<GetParameters>(session, domain_id, ns, name, fqn, service)
        }
        ParameterService::GetTypes => {
            create_param_client::<GetParameterTypes>(session, domain_id, ns, name, fqn, service)
        }
        ParameterService::Set => {
            create_param_client::<SetParameters>(session, domain_id, ns, name, fqn, service)
        }
        ParameterService::SetAtomically => create_param_client::<SetParametersAtomically>(
            session, domain_id, ns, name, fqn, service,
        ),
        ParameterService::List => {
            create_param_client::<ListParameters>(session, domain_id, ns, name, fqn, service)
        }
        ParameterService::Describe => {
            create_param_client::<DescribeParameters>(session, domain_id, ns, name, fqn, service)
        }
    }
}

fn create_param_client<Svc>(
    session: &mut session::ConcreteSession,
    domain_id: u32,
    own_namespace: &str,
    own_name: &str,
    remote_fqn: &str,
    service: ParameterService,
) -> Result<session::RmwServiceClient, NodeError>
where
    Svc: nros_core::RosService,
    Svc::Request: crate::rmw_type_registry::MessageForRmw,
    Svc::Reply: crate::rmw_type_registry::MessageForRmw,
{
    crate::rmw_type_registry::register_type::<Svc::Request>()?;
    crate::rmw_type_registry::register_type::<Svc::Reply>()?;
    let mut name = heapless::String::<256>::new();
    name.push_str(remote_fqn)
        .map_err(|_| NodeError::NameTooLong)?;
    name.push_str("/").map_err(|_| NodeError::NameTooLong)?;
    name.push_str(service.suffix())
        .map_err(|_| NodeError::NameTooLong)?;
    let mut info = ServiceInfo::new(&name, Svc::SERVICE_NAME, Svc::SERVICE_HASH)
        .with_domain(domain_id)
        .with_namespace(own_namespace);
    if !own_name.is_empty() {
        info = info.with_node_name(own_name);
    }
    let supported = session.supported_qos_policies();
    let qos = crate::executor::fit_runtime_qos(
        QoSProfile::parameter_services_default(),
        supported,
        "client",
        &name,
    );
    session.create_client(&info, qos).map_err(|e| {
        crate::executor::creation_refused(
            "parameter client",
            info.name,
            e,
            TransportError::ServiceClientCreationFailed,
        )
    })
}

#[cfg(all(test, not(feature = "rmw-cffi")))]
mod tests {
    use super::*;
    use crate::{
        mock::MockSession,
        parameter_client::{GetParametersReply, ValueKind, write_value},
    };
    use nros_core::RosService;

    fn client(session: &mut MockSession) -> ParameterClient {
        create(session, 0, "/ns", "me", "/ns/talker").expect("six clients")
    }

    /// A `GetParameters` reply carrying one integer, as the mock loads it.
    fn int_reply(v: i64) -> ([u8; 256], usize) {
        let mut buf = [0u8; 256];
        let len = {
            let mut w = CdrWriter::new_with_header(&mut buf).unwrap();
            w.write_sequence_len(1).unwrap();
            write_value(&mut w, &ValueRef::Integer(v)).unwrap();
            w.position()
        };
        (buf, len)
    }

    fn first_int(bytes: &[u8]) -> i64 {
        let reply = GetParametersReply::parse(bytes, 16).expect("a valid reply");
        match reply.iter().next().expect("one value").get() {
            ValueKind::Integer(v) => v,
            other => panic!("expected an integer, got {other:?}"),
        }
    }

    #[test]
    fn the_six_clients_name_the_remote_nodes_services_with_the_parameter_profile() {
        use nros_rcl_interfaces::srv::{GetParameters, SetParametersAtomically};
        let mut session = MockSession::new();
        let _c = client(&mut session);
        for s in ParameterService::ALL {
            let name = std::format!("/ns/talker/{}", s.suffix());
            let qos = session
                .created_qos(&name)
                .unwrap_or_else(|| panic!("{name} not created"));
            assert_eq!(qos, QoSProfile::parameter_services_default(), "{name}");
            assert_eq!(session.created_node(&name).as_deref(), Some("me"), "{name}");
        }
        assert_eq!(
            session.created_hash("/ns/talker/get_parameters").as_deref(),
            Some(GetParameters::SERVICE_HASH)
        );
        assert_eq!(
            session
                .created_hash("/ns/talker/set_parameters_atomically")
                .as_deref(),
            Some(SetParametersAtomically::SERVICE_HASH)
        );
    }

    #[test]
    fn a_reply_is_read_in_place_and_clears_the_pending_request() {
        let mut session = MockSession::new();
        let mut c = client(&mut session);
        assert!(
            c.try_take(ParameterService::Get).unwrap().is_none(),
            "nothing sent"
        );
        c.send_get(&["answer"]).unwrap();
        assert!(c.is_pending(ParameterService::Get));
        assert!(
            c.try_take(ParameterService::Get).unwrap().is_none(),
            "no reply yet"
        );
        let (data, len) = int_reply(42);
        c.clients[ParameterService::Get.index()].load_reply(data, len);
        let bytes = c
            .try_take(ParameterService::Get)
            .unwrap()
            .expect("the reply");
        assert_eq!(first_int(bytes), 42);
        assert!(!c.is_pending(ParameterService::Get));
    }

    #[test]
    fn a_second_send_on_a_busy_service_is_refused_until_abandoned() {
        let mut session = MockSession::new();
        let mut c = client(&mut session);
        c.send_get(&["a"]).unwrap();
        assert!(matches!(
            c.send_get(&["b"]),
            Err(ParameterClientError::Busy)
        ));
        // Another service is not busy.
        c.send_list(&[], super::super::DEPTH_RECURSIVE).unwrap();
        c.abandon(ParameterService::Get);
        c.send_get(&["b"]).unwrap();
    }

    #[test]
    fn a_late_reply_to_an_abandoned_request_is_dropped() {
        let mut session = MockSession::new();
        let mut c = client(&mut session);
        let old = c.send_get(&["a"]).unwrap();
        c.abandon(ParameterService::Get);
        let new = c.send_get(&["a"]).unwrap();
        assert_ne!(old, new);
        let get = ParameterService::Get.index();
        let (data, len) = int_reply(1);
        c.clients[get].load_reply_for(old, data, len);
        assert!(
            c.try_take(ParameterService::Get).unwrap().is_none(),
            "the old reply"
        );
        assert!(c.is_pending(ParameterService::Get));
        let (data, len) = int_reply(2);
        c.clients[get].load_reply_for(new, data, len);
        let bytes = c
            .try_take(ParameterService::Get)
            .unwrap()
            .expect("the new reply");
        assert_eq!(first_int(bytes), 2);
    }

    #[test]
    fn a_request_larger_than_the_buffer_is_refused_before_it_is_sent() {
        let mut session = MockSession::new();
        let mut c = client(&mut session);
        let long = [b'x'; PARAM_CLIENT_REPLY_BYTES];
        let long = core::str::from_utf8(&long).unwrap();
        assert!(matches!(
            c.send_get(&[long]),
            Err(ParameterClientError::RequestTooLarge)
        ));
        assert!(!c.is_pending(ParameterService::Get));
    }

    #[test]
    fn a_failed_service_client_drops_the_ones_already_made() {
        use core::sync::atomic::{AtomicUsize, Ordering};
        static CALLS: AtomicUsize = AtomicUsize::new(0);
        static LIVE: AtomicUsize = AtomicUsize::new(0);
        // The fourth of six creations fails.
        let mut session = MockSession::with_endpoint_create_fault(3, &CALLS, &LIVE);
        let mut slot = MaybeUninit::uninit();
        let made = create_in(&mut slot, &mut session, 0, "/ns", "me", "/ns/talker");
        assert!(matches!(
            made,
            Err(NodeError::Transport(
                TransportError::ServiceClientCreationFailed
            ))
        ));
        assert_eq!(CALLS.load(Ordering::SeqCst), 4, "it stopped at the failure");
        assert_eq!(
            LIVE.load(Ordering::SeqCst),
            0,
            "the three made were dropped"
        );
    }

    #[test]
    fn the_remote_name_is_absolute_relative_to_the_namespace_or_this_node() {
        let fqn = |ns: &str, own: &str, remote: &str| {
            let mut out = heapless::String::<256>::new();
            remote_fqn(&mut out, ns, own, remote).unwrap();
            out
        };
        assert_eq!(fqn("/ns", "me", "/other/talker"), "/other/talker");
        assert_eq!(fqn("/ns", "me", "talker"), "/ns/talker");
        assert_eq!(fqn("/ns", "me", ""), "/ns/me");
        assert_eq!(fqn("/", "me", "talker"), "/talker");
        assert_eq!(fqn("", "me", ""), "/me");
    }
}
