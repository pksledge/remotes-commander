//! A small address book of known peers, saved as plain text lines
//! (`id<TAB>alias<TAB>favourite`).

#[derive(Clone, Debug, PartialEq)]
pub struct Peer {
    pub id: String,
    pub alias: String,
    pub favourite: bool,
}

#[derive(Clone, Debug, Default)]
pub struct AddressBook {
    pub peers: Vec<Peer>,
}

impl AddressBook {
    /// Adds the peer or moves it to the top (most recent first).
    pub fn touch(&mut self, id: &str) {
        let peer = match self.peers.iter().position(|p| p.id == id) {
            Some(i) => self.peers.remove(i),
            None => Peer { id: id.to_string(), alias: String::new(), favourite: false },
        };
        self.peers.insert(0, peer);
    }

    pub fn remove(&mut self, id: &str) {
        self.peers.retain(|p| p.id != id);
    }

    pub fn to_text(&self) -> String {
        self.peers
            .iter()
            .map(|p| format!("{}\t{}\t{}\n", p.id, p.alias.replace(['\t', '\n'], " "), p.favourite as u8))
            .collect()
    }

    pub fn from_text(text: &str) -> Self {
        let peers = text
            .lines()
            .filter_map(|l| {
                let mut it = l.split('\t');
                let id = it.next()?.trim();
                (!id.is_empty()).then(|| Peer {
                    id: id.to_string(),
                    alias: it.next().unwrap_or("").to_string(),
                    favourite: it.next() == Some("1"),
                })
            })
            .collect();
        Self { peers }
    }
}
