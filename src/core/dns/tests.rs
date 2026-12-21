use super::handler::{query_with_retry, server_failure};
use hickory_proto::op::{Message, Query, ResponseCode};

#[tokio::test]
async fn retries_interrupted_query_once() {
    let mut calls = 0;
    let response = query_with_retry(|| {
        calls += 1;
        let attempt = calls;
        async move {
            if attempt == 1 {
                return Err(std::io::Error::from(std::io::ErrorKind::UnexpectedEof).into());
            }
            Ok(vec![42])
        }
    })
    .await
    .unwrap();
    assert_eq!(response, [42]);
    assert_eq!(calls, 2);
}

#[test]
fn failure_preserves_question_and_id() {
    let mut request = Message::query();
    request.metadata.id = 42;
    request.queries.push(Query::default());
    let bytes = server_failure(&request.to_vec().unwrap()).unwrap();
    let response = Message::from_vec(&bytes).unwrap();
    assert_eq!(response.metadata.id, 42);
    assert_eq!(response.queries, request.queries);
    assert_eq!(response.metadata.response_code, ResponseCode::ServFail);
}

#[test]
fn suppresses_ipv6_and_https_hints_for_fake_ip() {
    use hickory_proto::rr::{Name, RecordType};
    for kind in [RecordType::A, RecordType::AAAA, RecordType::HTTPS] {
        let mut request = Message::query();
        request
            .queries
            .push(Query::query(Name::from_ascii("a.example.").unwrap(), kind));
        let bytes =
            super::utils::synthetic(&request, "198.18.0.0/15".parse().unwrap(), "a.example", 60)
                .unwrap();
        let response = Message::from_vec(&bytes).unwrap();
        assert_eq!(response.answers.len(), usize::from(kind == RecordType::A));
        assert_eq!(response.metadata.id, request.metadata.id);
    }
}

#[test]
fn cached_response_changes_id_and_ages_ttl() {
    use hickory_proto::rr::{Name, RecordType};
    let mut q = Message::query();
    q.queries.push(Query::query(
        Name::from_ascii("ttl.test.").unwrap(),
        RecordType::A,
    ));
    let bytes =
        super::utils::synthetic(&q, "198.18.0.0/15".parse().unwrap(), "ttl.test", 40).unwrap();
    let entry = super::types::Entry {
        reply: Message::from_vec(&bytes).unwrap(),
        received: std::time::Instant::now(),
        ttl: 40,
    };
    for (age, ttl) in [(0, 40), (30, 10), (50, 0)] {
        let reply = Message::from_vec(&super::utils::render(&entry, 32, age).unwrap()).unwrap();
        assert_eq!(reply.metadata.id, 32);
        assert_eq!(reply.answers[0].ttl, ttl);
    }
}

#[tokio::test]
async fn coalesces_identical_queries_with_distinct_ids() {
    use crate::config::Config;
    use hickory_proto::rr::{Name, RData, Record, RecordType, rdata::A};
    use tokio::net::UdpSocket;
    let upstream = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let mut cfg = Config::default();
    cfg.dns.upstream_addr = upstream.local_addr().unwrap().to_string();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.yml");
    cfg.save(&path).unwrap();
    Config::load(&path).unwrap();
    let mut q = Message::query();
    let name = Name::from_ascii("coalesce.test.").unwrap();
    q.queries.push(Query::query(name.clone(), RecordType::A));
    let mut packet = q.to_vec().unwrap();
    packet[..2].copy_from_slice(&12u16.to_be_bytes());
    let mut other = packet.clone();
    other[..2].copy_from_slice(&15u16.to_be_bytes());
    let server = async {
        let mut buf = [0; 512];
        let (size, from) = upstream.recv_from(&mut buf).await.unwrap();
        let request = Message::from_vec(&buf[..size]).unwrap();
        let mut reply = Message::response(request.metadata.id, request.metadata.op_code);
        reply.queries = request.queries;
        reply.answers.push(Record::from_rdata(
            name,
            60,
            RData::A(A("192.0.2.1".parse().unwrap())),
        ));
        upstream
            .send_to(&reply.to_vec().unwrap(), from)
            .await
            .unwrap();
    };
    let (_, a, b) = tokio::join!(
        server,
        super::utils::cached(&packet, None, 12),
        super::utils::cached(&other, None, 15)
    );
    assert_eq!(Message::from_vec(&a.unwrap()).unwrap().metadata.id, 12);
    assert_eq!(Message::from_vec(&b.unwrap()).unwrap().metadata.id, 15);
    assert_eq!(
        upstream.try_recv(&mut [0; 512]).unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
}
