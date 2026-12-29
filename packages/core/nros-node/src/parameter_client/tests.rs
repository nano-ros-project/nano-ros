//! The client's wire against the two things it must agree with: the server in
//! this crate (`parameter_services::stream_*`) and the types generated from
//! upstream's `.srv` files (`nros_rcl_interfaces`).

extern crate std;

use std::{boxed::Box, vec, vec::Vec};

use nros_params::{
    NodeKey, ParameterDescriptor as Descriptor, ParameterServer, ParameterServerOps as _,
    ParameterType, ParameterValue as Value,
};
use nros_rcl_interfaces::srv::{GetParametersRequest, ListParametersRequest, SetParametersRequest};
use nros_serdes::{CdrReader, CdrWriter, Deserialize, SerError};

use super::*;
use crate::parameter_services::{
    stream_describe_parameters, stream_get_parameter_types, stream_get_parameters,
    stream_list_parameters, stream_set_parameters, stream_set_parameters_atomically,
};

const NODE: NodeKey = NodeKey::PRIMARY;
const BUF: usize = 1 << 16;

/// A server over leaked storage, as `parameter_services`' own tests build one.
#[inline(never)]
fn server() -> ParameterServer<'static> {
    let mut uninit = Box::<nros_params::ParameterStorage>::new_uninit();
    // SAFETY: `new_uninit` is sized and aligned for the type, and
    // `init_in_place` writes every slot before `assume_init` reads it.
    let table = unsafe {
        nros_params::ParameterStorage::init_in_place(uninit.as_mut_ptr());
        Box::leak(uninit.assume_init()).as_table()
    };
    let mut s = ParameterServer::new_in(table);
    let mut strs: heapless::Vec<heapless::String<256>, 32> = heapless::Vec::new();
    strs.push(heapless::String::try_from("a").unwrap()).unwrap();
    strs.push(heapless::String::try_from("bc").unwrap())
        .unwrap();
    // One value at a time: an array of them is ~100 KB on the stack.
    assert!(s.declare(NODE, "b", Value::Bool(true)), "declare b");
    assert!(s.declare(NODE, "i", Value::Integer(-7)), "declare i");
    assert!(s.declare(NODE, "d", Value::Double(2.5)), "declare d");
    assert!(
        s.declare(NODE, "s", Value::from_string("hello").unwrap()),
        "declare s"
    );
    assert!(
        s.declare(
            NODE,
            "bytes",
            Value::ByteArray(heapless::Vec::from_slice(&[1, 2, 3]).unwrap())
        ),
        "declare bytes"
    );
    assert!(
        s.declare(
            NODE,
            "bools",
            Value::BoolArray(heapless::Vec::from_slice(&[true, false]).unwrap())
        ),
        "declare bools"
    );
    assert!(
        s.declare(
            NODE,
            "ints",
            Value::IntegerArray(heapless::Vec::from_slice(&[1, -2, 3]).unwrap())
        ),
        "declare ints"
    );
    assert!(
        s.declare(
            NODE,
            "doubles",
            Value::DoubleArray(heapless::Vec::from_slice(&[0.5, 1.5]).unwrap())
        ),
        "declare doubles"
    );
    assert!(
        s.declare(NODE, "strs", Value::StringArray(strs)),
        "declare strs"
    );
    assert!(
        s.declare(NODE, "robot.speed", Value::Double(1.0)),
        "declare robot.speed"
    );
    assert!(
        s.declare(NODE, "robot.arm.joint", Value::Integer(3)),
        "declare robot.arm.joint"
    );
    assert!(
        s.declare_with_descriptor(
            NODE,
            "speed",
            Value::Double(1.0),
            Some(
                Descriptor::new("speed", ParameterType::Double)
                    .unwrap()
                    .with_description("wheel speed")
                    .with_float_range(0.0, 10.0, 0.5),
            ),
        )
    );
    assert!(
        s.declare_with_descriptor(
            NODE,
            "count",
            Value::Integer(4),
            Some(
                Descriptor::new("count", ParameterType::Integer)
                    .unwrap()
                    .with_integer_range(0, 100, 2)
                    .with_read_only(true),
            ),
        )
    );
    s
}

/// A request, as this client writes it, header included.
fn request(write: impl FnOnce(&mut CdrWriter<'_>) -> Result<(), SerError>) -> Vec<u8> {
    let mut buf = vec![0u8; BUF];
    let len = {
        let mut w = CdrWriter::new_with_header(&mut buf).unwrap();
        write(&mut w).unwrap();
        w.position()
    };
    buf.truncate(len);
    buf
}

/// The server's reply to `req`, header included.
fn serve(
    req: &[u8],
    handler: impl FnOnce(&mut CdrReader<'_>, &mut CdrWriter<'_>) -> Result<(), nros_rmw::TransportError>,
) -> Vec<u8> {
    let mut buf = vec![0u8; BUF];
    let len = {
        let mut r = CdrReader::new_with_header(req).unwrap();
        let mut w = CdrWriter::new_with_header(&mut buf).unwrap();
        handler(&mut r, &mut w).unwrap();
        w.position()
    };
    buf.truncate(len);
    buf
}

/// `bytes` decoded by the GENERATED type, on a thread with room for it.
///
/// The generated parameter messages are large (a `GetParametersResponse` is
/// about 1.17 MB) and their `deserialize` builds them on the stack, which
/// overflows a test thread's 2 MiB.
fn generated<M: Deserialize + Send + 'static>(bytes: &[u8]) -> Box<M> {
    let bytes = bytes.to_vec();
    std::thread::Builder::new()
        .stack_size(64 << 20)
        .spawn(move || {
            let mut r = CdrReader::new_with_header(&bytes).unwrap();
            let mut slot = Box::<M>::new_uninit();
            slot.write(M::deserialize(&mut r).unwrap());
            // SAFETY: written on the line above.
            unsafe { slot.assume_init() }
        })
        .unwrap()
        .join()
        .unwrap()
}

#[test]
fn a_get_request_is_what_the_generated_type_reads_and_the_reply_reads_back() {
    let s = server();
    let names = [
        "b", "i", "d", "s", "bytes", "bools", "ints", "doubles", "strs",
    ];
    let req = request(|w| write_names_request(w, &names));
    // The generated request type reads the same names.
    let as_generated = generated::<GetParametersRequest>(&req);
    let gen_names: Vec<&str> = as_generated.names.iter().map(|n| n.as_str()).collect();
    assert_eq!(gen_names, names);

    let reply = serve(&req, |r, w| stream_get_parameters(&s, NODE, r, w));
    let v = GetParametersReply::parse(&reply, 16).unwrap();
    assert_eq!(v.len(), names.len());
    let got: Vec<ValueView<'_>> = v.iter().collect();
    assert_eq!(got.len(), names.len(), "every value reads back");
    assert!(matches!(got[0].get(), ValueKind::Bool(true)));
    assert!(matches!(got[1].get(), ValueKind::Integer(-7)));
    assert!(matches!(got[2].get(), ValueKind::Double(d) if d == 2.5));
    assert!(matches!(got[3].get(), ValueKind::String("hello")));
    assert!(matches!(got[4].get(), ValueKind::ByteArray(&[1, 2, 3])));
    assert!(matches!(got[5].get(), ValueKind::BoolArray(&[1, 0])));
    let ValueKind::IntegerArray(ints) = got[6].get() else {
        panic!("ints")
    };
    assert_eq!(ints.iter().collect::<Vec<_>>(), [1, -2, 3]);
    let ValueKind::DoubleArray(ds) = got[7].get() else {
        panic!("doubles")
    };
    assert_eq!(ds.iter().collect::<Vec<_>>(), [0.5, 1.5]);
    let ValueKind::StringArray(ss) = got[8].get() else {
        panic!("strs")
    };
    assert_eq!(ss.iter().collect::<Vec<_>>(), ["a", "bc"]);
}

#[test]
fn a_get_naming_an_undeclared_parameter_reads_as_an_empty_reply() {
    // The server answers such a request with no values at all (as rclcpp
    // does), and the client must read that as an empty list, not as a
    // malformed reply.
    let s = server();
    let reply = serve(
        &request(|w| write_names_request(w, &["i", "nope"])),
        |r, w| stream_get_parameters(&s, NODE, r, w),
    );
    let v = GetParametersReply::parse(&reply, 16).unwrap();
    assert!(v.is_empty() && v.iter().next().is_none());
}

#[test]
fn a_get_reply_agrees_with_the_generated_reply_type() {
    let s = server();
    let names = ["i", "s", "ints", "strs"];
    let reply = serve(&request(|w| write_names_request(w, &names)), |r, w| {
        stream_get_parameters(&s, NODE, r, w)
    });
    let ours = GetParametersReply::parse(&reply, 16).unwrap();
    let theirs = generated::<nros_rcl_interfaces::srv::GetParametersResponse>(&reply);
    assert_eq!(ours.len(), theirs.values.len());
    for (o, t) in ours.iter().zip(theirs.values.iter()) {
        assert_eq!(o.type_id, t.type_);
        assert_eq!(o.integer_value, t.integer_value);
        assert_eq!(o.string_value, t.string_value.as_str());
        assert_eq!(
            o.integer_array.iter().collect::<Vec<_>>(),
            t.integer_array_value.iter().copied().collect::<Vec<_>>()
        );
        assert_eq!(
            o.string_array.iter().collect::<Vec<_>>(),
            t.string_array_value
                .iter()
                .map(|x| x.as_str())
                .collect::<Vec<_>>()
        );
    }
}

#[test]
fn a_set_request_applies_and_its_results_read_back() {
    let mut s = server();
    let mut staged = Box::new(Value::NotSet);
    let params = [
        ("i", ValueRef::Integer(42)),
        ("s", ValueRef::String("world")),
        ("ints", ValueRef::IntegerArray(&[9, 8])),
        // Read-only: refused with a reason.
        ("count", ValueRef::Integer(6)),
    ];
    let req = request(|w| write_set_request(w, &params));
    let as_generated = generated::<SetParametersRequest>(&req);
    assert_eq!(as_generated.parameters.len(), params.len());
    assert_eq!(
        as_generated.parameters[1].value.string_value.as_str(),
        "world"
    );

    let reply = serve(&req, |r, w| {
        stream_set_parameters(&mut s, &mut staged, NODE, r, w)
    });
    let results: Vec<SetResultView<'_>> = SetParametersReply::parse(&reply, 16)
        .unwrap()
        .iter()
        .collect();
    assert_eq!(results.len(), 4);
    assert!(results[0].successful && results[1].successful && results[2].successful);
    assert!(
        !results[3].successful && !results[3].reason.is_empty(),
        "{results:?}"
    );
    assert!(matches!(s.get(NODE, "i"), Some(Value::Integer(42))));
    assert!(matches!(s.get(NODE, "s"), Some(Value::String(v)) if v.as_str() == "world"));
}

#[test]
fn a_set_atomically_request_is_all_or_nothing() {
    let mut s = server();
    let mut staged = Box::new(Value::NotSet);
    let refused = request(|w| {
        write_set_request(
            w,
            &[("i", ValueRef::Integer(1)), ("count", ValueRef::Integer(6))],
        )
    });
    let reply = serve(&refused, |r, w| {
        stream_set_parameters_atomically(&mut s, &mut staged, NODE, r, w)
    });
    let result = parse_set_atomically_reply(&reply).unwrap();
    assert!(!result.successful && !result.reason.is_empty());
    assert!(
        matches!(s.get(NODE, "i"), Some(Value::Integer(-7))),
        "nothing applied"
    );

    let ok = request(|w| write_set_request(w, &[("i", ValueRef::Integer(1))]));
    let reply = serve(&ok, |r, w| {
        stream_set_parameters_atomically(&mut s, &mut staged, NODE, r, w)
    });
    assert!(parse_set_atomically_reply(&reply).unwrap().successful);
    assert!(matches!(s.get(NODE, "i"), Some(Value::Integer(1))));
}

#[test]
fn a_list_request_selects_by_prefix_and_depth() {
    let s = server();
    let req = request(|w| write_list_request(w, &["robot"], DEPTH_RECURSIVE));
    let as_generated = generated::<ListParametersRequest>(&req);
    assert_eq!(as_generated.depth, DEPTH_RECURSIVE);
    assert_eq!(as_generated.prefixes[0].as_str(), "robot");

    let reply = serve(&req, |r, w| stream_list_parameters(&s, NODE, r, w));
    let list = ListParametersReply::parse(&reply, 16).unwrap();
    let mut names: Vec<&str> = list.names.iter().collect();
    names.sort_unstable();
    assert_eq!(names, ["robot.arm.joint", "robot.speed"]);
    assert!(
        list.prefixes.iter().any(|p| p == "robot"),
        "{:?}",
        list.prefixes
    );
}

#[test]
fn a_describe_reply_carries_the_ranges_and_flags() {
    let s = server();
    let reply = serve(
        &request(|w| write_names_request(w, &["speed", "count"])),
        |r, w| stream_describe_parameters(&s, NODE, r, w),
    );
    let d: Vec<DescriptorView<'_>> = DescribeParametersReply::parse(&reply, 16)
        .unwrap()
        .iter()
        .collect();
    assert_eq!(d.len(), 2);
    assert_eq!(d[0].name, "speed");
    assert_eq!(d[0].description, "wheel speed");
    assert_eq!(d[0].floating_point_range, Some((0.0, 10.0, 0.5)));
    assert_eq!(d[1].integer_range, Some((0, 100, 2)));
    assert!(d[1].read_only);
}

#[test]
fn a_types_reply_reads_each_type() {
    let s = server();
    let reply = serve(
        &request(|w| write_names_request(w, &["b", "strs", "d"])),
        |r, w| stream_get_parameter_types(&s, NODE, r, w),
    );
    assert_eq!(
        parse_get_types_reply(&reply, 16).unwrap(),
        [
            parameter_type::BOOL,
            parameter_type::STRING_ARRAY,
            parameter_type::DOUBLE
        ]
    );
}

#[test]
fn a_reply_past_the_cap_is_refused_and_a_cut_one_is_malformed() {
    let s = server();
    let reply = serve(
        &request(|w| write_names_request(w, &["b", "i", "d"])),
        |r, w| stream_get_parameters(&s, NODE, r, w),
    );
    assert_eq!(
        GetParametersReply::parse(&reply, 2).err(),
        Some(ReplyError::TooMany { count: 3, cap: 2 })
    );
    for cut in [5, reply.len() / 2, reply.len() - 1] {
        assert!(
            matches!(
                GetParametersReply::parse(&reply[..cut], 16),
                Err(ReplyError::Malformed(_))
            ),
            "a reply cut at {cut} of {} parses",
            reply.len()
        );
    }
}
