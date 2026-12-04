// Quick check of the RustDesk core against the configured server: `cargo run --example rdcheck <ID>`.
fn main() {
    let peer = std::env::args().nth(1).unwrap_or_else(|| "000000000".into());
    let cfg = rd_core::Config::from_rustdesk().unwrap_or_default();
    for p in rd_core::probe_servers(&cfg) {
        println!("{}: {} {}", p.role, p.ok, p.detail);
    }
    let mut log = |l: String| println!("  {l}");
    match rd_core::connect_relay(&cfg, &peer, rd_core::messages::ConnType::Default, &mut log)
        .and_then(|mut link| link.await_peer(rd_core::rendezvous::PEER_HELLO_WAIT))
    {
        Ok(h) => println!("erreicht: verified={} encrypted={} password={}", h.verified, h.encrypted, h.login_challenge.is_some()),
        Err(f) => println!("Fehler: {}", f.text()),
    }
}
