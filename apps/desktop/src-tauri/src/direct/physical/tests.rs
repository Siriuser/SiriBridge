use super::*;
use simple_dns::{ResourceRecord, rdata::CNAME};
use tokio::net::TcpListener;

const HOST: &str = "siri.example.com";
const TARGET: &str = "nas.example.com";
const WAN: Ipv4Addr = Ipv4Addr::new(8, 8, 8, 8);

#[test]
fn prefers_unscoped_physical_default_and_handles_loss_of_wifi() {
    let router = Ipv4Addr::new(192, 168, 1, 1);
    let source = Ipv4Addr::new(192, 168, 1, 20);
    let routes = format!(
        "default {router} UGSc utun8\ndefault link#3 UCSIg bridge100\ndefault {router} UGScIg en4\ndefault {router} UGScg en0"
    );
    let entry = |n: &str, num: u8, active: &str| {
        format!(
            "{n}: flags=<UP> mtu 1500 index {num}\n\tinet {source} netmask mask\n\tstatus: {active}\n"
        )
    };
    let lan = entry("en4", 7, "active");
    let wifi = entry("en0", 5, "active");
    let other = entry("utun8", 8, "active") + &entry("bridge100", 4, "active");
    let picked = select(&routes, &(other.clone() + &lan + &wifi)).unwrap();
    assert_eq!(picked.name, "en0");
    assert_eq!(picked.index.get(), 5);
    assert!(select(&routes, &other).is_none());
    assert!(select("", &wifi).is_none());
    assert!(select(&routes, &entry("en0", 5, "inactive")).is_none());
    let second = select(&routes, &lan).unwrap();
    assert_eq!(second.name, "en4");
    assert!(picked.confirm(&second).is_err());
    let mut changed = picked.clone();
    changed.gateway = Ipv4Addr::new(10, 0, 0, 1);
    assert!(picked.confirm(&changed).is_err());
    changed = picked.clone();
    changed.source = Ipv4Addr::new(10, 0, 0, 8);
    assert!(picked.confirm(&changed).is_err());
}

#[test]
fn physical_dns_prefers_dhcp_and_excludes_tunnels_and_fake_ip() {
    let a = Ipv4Addr::new(192, 168, 5, 1);
    let b = Ipv4Addr::new(192, 168, 5, 2);
    let fake = Ipv4Addr::new(198, 18, 0, 2);
    let scoped = format!(
        "resolver #1\n nameserver[0] : {WAN}\n if_index : 2 (utun8)\nresolver #2\n nameserver[0] : {b}\n nameserver[1] : {a}\n nameserver[2] : {fake}\n if_index : 7 (en0)\n"
    );
    assert_eq!(
        nameservers("en0", &a.to_string(), &scoped),
        vec![SocketAddr::from((a, 53)), SocketAddr::from((b, 53))]
    );
    assert!(nameservers("en4", &fake.to_string(), &scoped).is_empty());
}

fn response(id: u16, address: Ipv4Addr) -> Packet<'static> {
    let mut packet = Packet::new_reply(id);
    packet.questions.push(Question::new(
        Name::new(HOST).unwrap(),
        TYPE::A.into(),
        CLASS::IN.into(),
        false,
    ));
    packet.answers.push(ResourceRecord::new(
        Name::new(HOST).unwrap(),
        CLASS::IN,
        60,
        RData::CNAME(CNAME(Name::new(TARGET).unwrap())),
    ));
    packet.answers.push(ResourceRecord::new(
        Name::new(TARGET).unwrap(),
        CLASS::IN,
        60,
        RData::A(address.into()),
    ));
    packet
}

#[test]
fn only_accepts_an_exact_response_with_a_public_address_on_its_chain() {
    let mut p = response(23, WAN);
    let data = p.build_bytes_vec_compressed().unwrap();
    assert_eq!(answers(&data, HOST, 23).unwrap(), vec![WAN]);
    assert!(answers(&data, HOST, 24).is_none());
    assert!(answers(&data, TARGET, 23).is_none());
    assert!(answers(&data[..10], HOST, 23).is_none());
    p.answers.remove(0);
    assert!(answers(&p.build_bytes_vec().unwrap(), HOST, 23).is_none());
    for ip in [
        Ipv4Addr::LOCALHOST,
        Ipv4Addr::new(198, 18, 0, 1),
        Ipv4Addr::new(192, 168, 1, 1),
    ] {
        assert!(answers(&response(23, ip).build_bytes_vec().unwrap(), HOST, 23).is_none());
    }
    let mut truncated = response(23, WAN);
    truncated.set_flags(PacketFlag::TRUNCATION);
    assert!(answers(&truncated.build_bytes_vec().unwrap(), HOST, 23).is_none());
}

#[tokio::test]
async fn bound_udp_rejects_synthetic_ip_and_retries_tcp_on_the_same_interface() {
    let tcp = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let addr = tcp.local_addr().unwrap();
    let udp = UdpSocket::bind(addr).await.unwrap();
    let mut path = Path::loopback();
    path.dns.push(addr);
    let server = tokio::spawn(async move {
        let mut buf = [0; 512];
        let (n, src) = udp.recv_from(&mut buf).await.unwrap();
        let packet = Packet::parse(&buf[..n]).unwrap();
        let bad = response(packet.id(), Ipv4Addr::new(198, 18, 0, 1))
            .build_bytes_vec()
            .unwrap();
        udp.send_to(&bad, src).await.unwrap();
        let (mut stream, peer) = tcp.accept().await.unwrap();
        assert!(peer.ip().is_loopback());
        let mut query = vec![0; stream.read_u16().await.unwrap() as usize];
        stream.read_exact(&mut query).await.unwrap();
        assert_eq!(query, &buf[..n]);
        let valid = response(packet.id(), WAN)
            .build_bytes_vec_compressed()
            .unwrap();
        stream.write_u16(valid.len() as u16).await.unwrap();
        stream.write_all(&valid).await.unwrap();
    });
    let addrs = path
        .resolve(HOST.parse().unwrap())
        .await
        .unwrap()
        .collect::<Vec<_>>();
    assert_eq!(addrs, vec![SocketAddr::from((WAN, 0))]);
    server.await.unwrap();
}

#[tokio::test]
async fn unavailable_interface_or_missing_dns_never_uses_default_route() {
    let mut path = Path::loopback();
    assert!(path.lookup(HOST).await.is_err());
    path.index = NonZeroU32::new(u32::MAX).unwrap();
    assert!(path.client().is_err());
}

#[test]
#[ignore = "explicit macOS device smoke test, no packets sent"]
fn macos_bind_physical_without_traffic() {
    let path = detect().unwrap();
    for kind in [Type::DGRAM, Type::STREAM] {
        let s = path.bound(kind).unwrap();
        assert_eq!(s.device_index_v4().unwrap(), Some(path.index));
        assert!(
            s.local_addr()
                .unwrap()
                .as_socket_ipv4()
                .is_some_and(|s| *s.ip() == path.source)
        );
    }
    path.client().unwrap();
}
