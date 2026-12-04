//! Live check against the configured server: key exchange, online request and
//! (with a peer ID as argument) a connection attempt, directly or over the relay.
//! `cargo run --example probe --no-default-features -- [peer-id]`

use rd_core::messages::ConnType;
use rd_core::rendezvous::PEER_HELLO_WAIT;
use rd_core::Config;

fn main() {
    let cfg = Config::from_rustdesk().unwrap_or_default();
    println!("server: {:?}", cfg.rendezvous_servers().iter().map(|s| s.to_string()).collect::<Vec<_>>());
    println!("relay:  {}", cfg.relay_server());
    println!("key:    {}", cfg.key_status());

    let peers: Vec<String> = std::env::args().skip(1).collect();
    let ask = if peers.is_empty() { vec!["000000000".to_string()] } else { peers.clone() };
    match rd_core::online_states(&cfg, &ask) {
        Ok(s) => println!("online: {:?}", ask.iter().zip(s).collect::<Vec<_>>()),
        Err(f) => println!("online check failed: {}", f.text()),
    }

    if let Some(peer) = peers.first() {
        let mut log = |l: String| println!("  {l}");
        // Directly where possible, else over the relay (RC_RUSTDESK_RELAY=1: relay only).
        match rd_core::reach_peer(&cfg, peer, ConnType::Default, PEER_HELLO_WAIT, &mut log) {
            Ok((link, h)) => println!(
                "peer reached {}: identity verified {}, encrypted {}, login challenge {}",
                if link.direct { "directly" } else { "over the relay" },
                h.verified,
                h.encrypted,
                h.login_challenge.is_some()
            ),
            Err(f) => println!("connect failed: {}", f.text()),
        }
    }
}
