//! LAN 검색은 주소 힌트만 제공한다. 초대·서버 지문·등록은 기존 전송층만 처리한다.
use std::net::{IpAddr, Ipv4Addr, SocketAddrV4};
use std::time::{Duration, Instant};

use if_addrs::{IfAddr, Ifv4Addr};
use mdns_sd::{DaemonEvent, IfKind, ServiceDaemon, ServiceEvent, ServiceInfo};

const SERVICE: &str = "_kanseito._tcp.local.";
const FAILED: &str = "MDNS_FAILED";
const NO_LAN: &str = "MDNS_LAN_REQUIRED";
const MAX_RESULTS: usize = 8;

fn on_lan(local: &Ifv4Addr, ip: Ipv4Addr) -> bool {
    let mask = u32::from(local.netmask);
    let host = u32::from(ip) & !mask;
    local.ip.is_private()
        && ip.is_private()
        && mask != 0
        && mask.leading_ones() == mask.count_ones()
        && (u32::from(ip) & mask) == (u32::from(local.ip) & mask)
        && host != 0
        && host != !mask
}

fn interfaces() -> Result<Vec<Ifv4Addr>, &'static str> {
    let mut lans = Vec::new();
    for interface in if_addrs::get_if_addrs().map_err(|_| FAILED)? {
        if let IfAddr::V4(local) = interface.addr
            && on_lan(&local, local.ip)
        {
            lans.push(local);
        }
    }
    if lans.is_empty() {
        Err(NO_LAN)
    } else {
        Ok(lans)
    }
}

/// 먼저 모든 인터페이스를 제외한 다음 허용한 주소에서만 등록·탐색한다.
pub(super) struct Session {
    daemon: ServiceDaemon,
    registered: Option<String>,
}

impl Session {
    fn open(ips: Vec<IpAddr>) -> Result<Self, &'static str> {
        let session = Self {
            daemon: ServiceDaemon::new().map_err(|_| FAILED)?,
            registered: None,
        };
        session
            .daemon
            .disable_interface(IfKind::All)
            .map_err(|_| FAILED)?;
        session.daemon.enable_interface(ips).map_err(|_| FAILED)?;
        Ok(session)
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        if let Some(name) = &self.registered
            && self.daemon.unregister(name).is_err()
        {
            eprintln!("kanseito: mDNS unregister failed");
        }
        // 명령은 순서대로 처리된다. 부분 등록 실패 때도 반드시 데몬을 종료한다.
        if !self
            .daemon
            .shutdown()
            .is_ok_and(|rx| rx.recv_timeout(Duration::from_millis(250)).is_ok())
        {
            eprintln!("kanseito: mDNS shutdown not confirmed");
        }
    }
}

pub(super) fn private_bind(addr: &str) -> Option<SocketAddrV4> {
    addr.parse::<SocketAddrV4>()
        .ok()
        .filter(|a| a.ip().is_private() && a.port() != 0)
}

fn local_bind(addr: &str, lans: &[Ifv4Addr]) -> Option<SocketAddrV4> {
    private_bind(addr).filter(|a| lans.iter().any(|local| local.ip == *a.ip()))
}

fn announcement(addr: SocketAddrV4) -> Result<ServiceInfo, &'static str> {
    let instance = format!("kanseito-{:016x}", rand::random::<u64>());
    ServiceInfo::new(
        SERVICE,
        &instance,
        &format!("{instance}.local."),
        IpAddr::V4(*addr.ip()),
        addr.port(),
        None,
    )
    .map_err(|_| FAILED)
}

pub(super) fn advertise(bound: &[String]) -> Result<Vec<Session>, &'static str> {
    let lans = interfaces()?;
    let mut sessions = Vec::new();
    let mut monitors = Vec::new();
    for addr in bound.iter().filter_map(|s| local_bind(s, &lans)) {
        // 서로 겹치는 서브넷에서도 다른 인터페이스로 주소를 광고하지 않는다.
        let mut session = Session::open(vec![IpAddr::V4(*addr.ip())])?;
        let info = announcement(addr)?;
        monitors.push(session.daemon.monitor().map_err(|_| FAILED)?);
        session.registered = Some(info.get_fullname().to_owned());
        session.daemon.register(info).map_err(|_| FAILED)?;
        sessions.push(session);
    }
    if sessions.is_empty() {
        return Err(NO_LAN);
    }
    // register 성공은 명령 접수만 의미한다. 이름 탐색 후 실제 광고가 시작돼야 켜짐으로 표시한다.
    let deadline = Instant::now() + Duration::from_secs(3);
    for monitor in monitors {
        loop {
            match monitor.recv_deadline(deadline).map_err(|_| FAILED)? {
                DaemonEvent::Announce(..) => break,
                DaemonEvent::Error(_) => return Err(FAILED),
                _ => continue,
            }
        }
    }
    Ok(sessions)
}

fn collect(info: &ServiceInfo, lans: &[Ifv4Addr], found: &mut Vec<SocketAddrV4>) {
    if info.get_type() != SERVICE || info.get_port() == 0 {
        return;
    }
    for ip in info.get_addresses() {
        if found.len() == MAX_RESULTS {
            break;
        }
        if let IpAddr::V4(ip) = ip
            && lans.iter().any(|local| on_lan(local, *ip))
        {
            let addr = SocketAddrV4::new(*ip, info.get_port());
            if !found.contains(&addr) {
                found.push(addr);
            }
        }
    }
}

/// 사용자 요청 한 번에 한정된 동기 탐색. UI의 백그라운드 실행기에서 호출한다.
pub fn browse() -> Result<Vec<SocketAddrV4>, &'static str> {
    let lans = interfaces()?;
    let session = Session::open(lans.iter().map(|local| IpAddr::V4(local.ip)).collect())?;
    let events = session.daemon.browse(SERVICE).map_err(|_| FAILED)?;
    let deadline = Instant::now() + Duration::from_secs(3);
    let mut found = Vec::new();
    while found.len() < MAX_RESULTS && Instant::now() < deadline {
        match events.recv_deadline(deadline) {
            Ok(ServiceEvent::ServiceResolved(info)) => collect(&info, &lans, &mut found),
            Ok(_) => continue,
            Err(_) if events.is_disconnected() => return Err(FAILED),
            Err(_) => break,
        }
    }
    drop(events);
    session.daemon.stop_browse(SERVICE).map_err(|_| FAILED)?;
    found.sort_unstable();
    Ok(found)
}

/// 표시 전용 교집합. 검색 결과로 초대를 만들거나 변경하지 않는다.
pub fn matches_invite(invite: &str, found: &[SocketAddrV4]) -> Vec<SocketAddrV4> {
    let Ok(inv) = super::decode_invite(invite) else {
        return Vec::new();
    };
    if inv.e <= super::now() || super::pin32(&inv.p).is_err() || super::pin32(&inv.s).is_err() {
        return Vec::new();
    }
    inv.a
        .iter()
        .filter_map(|s| private_bind(s))
        .filter(|a| found.contains(a))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::network::link::{Invite, b64e, encode_invite, now};

    fn lan() -> Ifv4Addr {
        Ifv4Addr {
            ip: Ipv4Addr::new(192, 168, 10, 20),
            netmask: Ipv4Addr::new(255, 255, 255, 0),
            prefixlen: 24,
            broadcast: Some(Ipv4Addr::new(192, 168, 10, 255)),
        }
    }

    #[test]
    fn announcement_only_exposes_the_bound_private_endpoint_and_anonymous_name() {
        let lans = [lan()];
        for addr in [
            "127.0.0.1:80",
            "100.64.0.1:80",
            "8.8.8.8:80",
            "[fd00::1]:80",
            "192.168.10.20:0",
            "192.168.10.21:80",
        ] {
            assert_eq!(local_bind(addr, &lans), None, "{addr}");
        }
        let addr = local_bind("192.168.10.20:8543", &lans).unwrap();
        let info = announcement(addr).unwrap();
        assert_eq!(info.get_type(), "_kanseito._tcp.local.");
        assert_eq!(info.get_port(), 8543);
        assert_eq!(
            info.get_addresses(),
            &std::collections::HashSet::from([IpAddr::V4(lan().ip)])
        );
        assert!(!info.is_addr_auto());
        assert!(info.get_properties().is_empty());
        let instance = info.get_hostname().strip_suffix(".local.").unwrap();
        let nonce = instance.strip_prefix("kanseito-").unwrap();
        assert_eq!(nonce.len(), 16);
        assert!(nonce.bytes().all(|b| b.is_ascii_hexdigit()));
        assert_eq!(info.get_fullname(), format!("{instance}.{SERVICE}"));
    }

    #[test]
    fn results_are_bounded_unique_numeric_hosts_on_the_local_subnet_only() {
        let lans = [lan()];
        let mut found = Vec::new();
        let resolve = |ty: &str, port, ips| {
            ServiceInfo::new(
                ty,
                "untrusted",
                "other.local.",
                ips,
                port,
                &[("invite", "ignored")][..],
            )
            .unwrap()
        };
        let ips = "192.168.10.42,192.168.10.0,192.168.10.255,192.168.11.42,100.64.1.2,127.0.0.1,8.8.8.8,fd00::1";
        collect(&resolve("_other._tcp.local.", 8543, ips), &lans, &mut found);
        collect(&resolve(SERVICE, 0, ips), &lans, &mut found);
        assert!(found.is_empty());
        for _ in 0..2 {
            collect(&resolve(SERVICE, 8543, ips), &lans, &mut found);
        }
        assert_eq!(
            found,
            ["192.168.10.42:8543".parse::<SocketAddrV4>().unwrap()]
        );
        for port in 1..=16 {
            collect(&resolve(SERVICE, port, ips), &lans, &mut found);
        }
        assert_eq!(found.len(), MAX_RESULTS);
        let mut no_mask = lan();
        no_mask.netmask = Ipv4Addr::UNSPECIFIED;
        assert!(!on_lan(&no_mask, Ipv4Addr::new(10, 0, 0, 1)));
    }

    #[test]
    fn discovery_cannot_extend_or_replace_an_invite() {
        let mut invite = Invite {
            a: vec!["100.64.2.4:8543".into(), "192.168.10.42:8543".into()],
            p: b64e(&[1; 32]),
            s: b64e(&[2; 32]),
            e: now() + 300,
        };
        let found = [
            "192.168.10.42:1234".parse().unwrap(),
            "192.168.10.43:8543".parse().unwrap(),
            "192.168.10.42:8543".parse().unwrap(),
        ];
        let marked = |inv: &Invite| matches_invite(&encode_invite(inv).unwrap(), &found);
        assert!(matches_invite("", &found).is_empty());
        assert_eq!(marked(&invite), [found[2]]);
        assert!(matches_invite(&encode_invite(&invite).unwrap(), &found[..2]).is_empty());
        invite.a.push("8.8.8.8:8543".into());
        assert!(marked(&invite).is_empty());
        invite.a.pop();
        invite.s.clear();
        assert!(marked(&invite).is_empty());
        invite.s = b64e(&[2; 32]);
        invite.p.clear();
        assert!(marked(&invite).is_empty());
        invite.p = b64e(&[1; 32]);
        invite.e = now() - 1;
        assert!(marked(&invite).is_empty());
    }
}
