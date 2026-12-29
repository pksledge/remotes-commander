# SSH Commander – verschlüsselte Austauschdatei (`.sshc`)

Settings › Daten › „Verschlüsselter Austausch“ writes and reads this file. It
carries everything the app stores (hosts, snippets, port-forwarding rules,
settings, history) and, if chosen, the SSH key pairs from `~/.ssh`. Any other
app — the planned iOS version included — can read it with the steps below.

## Outer file (UTF-8 JSON, not secret)

```json
{
  "format": "ssh-commander-export",
  "version": 1,
  "kdf": "pbkdf2-sha256",
  "rounds": 600000,
  "salt": "<base64, 16 bytes>",
  "cipher": "aes-256-gcm",
  "nonce": "<base64, 12 bytes>",
  "data": "<base64: ciphertext followed by the 16-byte GCM tag>"
}
```

## Opening it

1. `key = PBKDF2-HMAC-SHA256(password as UTF-8, salt, rounds, 32 bytes)`
   — on iOS `CCKeyDerivationPBKDF(kCCPBKDF2, …, kCCPRFHmacAlgSHA256, rounds, …)`.
   Check: `PBKDF2-HMAC-SHA256("passwd", "salt", 1)` starts with `55 ac 04 6e`.
2. `plaintext = AES-256-GCM-decrypt(key, nonce, data)` — no associated data; the
   last 16 bytes of `data` are the tag. On iOS:
   `AES.GCM.open(AES.GCM.SealedBox(nonce:ciphertext:tag:), using: SymmetricKey(data: key))`.
   A failed tag check means a wrong password or a changed file.
3. `plaintext` is UTF-8 JSON:

```json
{
  "app": "SSH Commander",
  "version": 1,
  "created": 1793800000,
  "vault": {
    "next_id": 12,
    "hosts":    [{ "id": 1, "label": "", "address": "", "port": 22, "username": "",
                   "identity_file": "", "group": "", "tags": "", "color": 0,
                   "startup_command": "", "last_connected": 0 }],
    "snippets": [{ "id": 8, "name": "", "command": "", "group": "" }],
    "forwards": [{ "id": 10, "label": "", "host_id": 1, "kind": "Local",
                   "bind_port": 8080, "dest_host": "localhost", "dest_port": 80 }],
    "history":  [{ "time": 0, "host_label": "", "target": "", "kind": "" }],
    "terminal_font_size": 14.0, "ui_zoom": 1.0, "local_shell": "",
    "keepalive_secs": 0, "history_off": false
  },
  "keys": [{ "name": "id_ed25519", "private": "-----BEGIN OPENSSH PRIVATE KEY-----…",
             "public": "ssh-ed25519 AAAA… comment" }],
  "ssh_config": "Host pve\n  HostName 198.51.100.43\n…",
  "known_hosts": "198.51.100.43 ssh-ed25519 AAAA…\n…"
}
```

`ssh_config` and `known_hosts` are the full text of `~/.ssh/config` and
`~/.ssh/known_hosts`; both are optional.

`kind` is `"Local"`, `"Remote"` or `"Dynamic"`. Unknown fields should be
ignored and missing ones take their defaults, so newer files stay readable.

Readers should also accept `"kdf": "argon2id"` with `m_cost` (KiB), `t_cost`,
`p_cost` (Argon2id v0x13, 32-byte output) — only early test builds wrote that.
All base64 is standard with padding (RFC 4648 §4).

The app was called SSH Commander before it became Remotes! Commander. The names
from that time stay as identifiers — `"format": "ssh-commander-export"`,
`"app": "SSH Commander"`, the file names and the sync server's
`"name": "SSH Commander Sync"` — so older files, servers and devices keep working.

## Writing it

Always `pbkdf2-sha256` with 600 000 rounds, a fresh random 16-byte salt and
12-byte nonce for every file; never reuse a nonce with the same key. Passwords must be at least 8 characters.

## Importing

- **Zusammenführen** (merge): hosts are matched by address + user + port;
  snippets by name + command; rules by label + port. Only new ones are added,
  with new ids; rules are pointed at the matching host.
- **Ersetzen** (replace): the stored data is replaced by the file's.
- Keys are written to `~/.ssh/<name>` and `<name>.pub`. An existing key is
  never overwritten: an identical one is skipped, a different one is saved as
  `<name>_import`.
- `ssh_config`: if there is no config yet it is written as is; otherwise only
  `Host`/`Match` blocks whose names don't exist yet are appended, and the old
  file is kept as `config.bak`.
- `known_hosts`: lines that are missing are appended.

## Sync (shared storage point)

The same file is used to keep devices in step. Inside the encrypted contents
there is then an extra, optional section:

```json
"sync": { "revision": 7, "writer": "<device id>",
          "devices": [{ "id": "", "name": "", "platform": "windows", "last_seen": 0 }] }
```

The file lives either in a shared folder (`SSH-Commander-Sync.sshc`) or on the
SSH Commander sync server (`app/server`, usually a Docker container reached
over Tailscale). The server never decrypts anything; its API, with
`Authorization: Bearer <SSHC_TOKEN>`:

| Call | Meaning |
|---|---|
| `GET /health` | no token; `{"ok":true,"name":"SSH Commander Sync"}` |
| `GET /api/v1/vault` | `{revision, updated, writer, data}`; `data` is the encrypted file above; 404 while empty |
| `PUT /api/v1/vault` | `{base_revision, device_id, data}` → `{revision}`, or 409 if someone wrote in between |
| `GET /api/v1/wait?since=N` | waits up to 25 s and answers as soon as the revision differs from N |
| `POST /api/v1/devices` | `{id, name, platform, app_version}` registers or refreshes a device → `{devices}` |

Every device keeps the last synced state ("base") and merges three ways: a
change on only one side wins, a delete travels unless the other side changed
the item, and on a 409 the device reads again, merges and retries. While the
storage can't be reached the app works from its local copy and shares the
changes afterwards.

### Marks on SSH keys (schema 8)

`keys` is the union of what the devices share – a key deleted on one device used to
come back from the others. Since schema 8 the vault carries marks every device follows:

```json
"key_marks": [
  { "fingerprint": "SHA256:…", "name": "id_ed25519_alt", "state": "retired", "at": 1795000000, "by": "Büro-PC" },
  { "fingerprint": "SHA256:…", "name": "id_technik", "state": "local", "home": "<device id>", "at": 1795000000, "by": "Büro-PC" }
]
```

- `fingerprint` is what `ssh-keygen -l` shows for the public part (SHA-256 of the key
  blob, base64 without padding). A key is told by it, never by its name.
- `retired`: no device takes the key in again, every device removes its copy, and the
  key is taken out of `keys` on every sync – whoever put it back. For good.
- `local`: the key stays on the device `home` and is not shared; the other devices
  remove their copy. `shared` takes a `local` back. A `local` without `home` is no mark.
- Merging asks no base: the marks of both sides are united. For one key, `retired`
  beats everything (the earliest stays); otherwise the later `at` wins, ties by
  `state` and then `home` (compared byte by byte). The list is sorted by fingerprint.
  So a device that doesn't carry a mark – an older app dropped it, the device was
  offline – never takes it back.
- A device adds a key of its own to `keys` only when it is on that device's list of
  shared keys (per device, not in the file). Keys that arrive through the sync count
  as shared.
- An app older than schema 8 knows none of this: it keeps putting its keys back and
  writes the vault without the marks. Every newer device restores the marks and takes
  the keys out again at its next sync, and never imports them.

### Sleep command and Vaultwarden entry (schema 10)

Two optional texts of a host, left out while they are empty:

- `sleep_command`: what puts the machine to sleep, run over SSH.
- `vault_item`: name or id of the entry in the user's own Vaultwarden (or Bitwarden)
  that holds the password. Only this name is shared. Server, account, the master
  password and everything read from the vault stay on the device: a password that came
  from there is never written into `hosts`.

A file with a lower `schema` was written by an app that knows neither: they are missing
there because the app dropped them, not because someone cleared them. A newer device
keeps its own values then.

### Sharing and VNC clipboard (schema 11)

Two optional fields of a host:

- `rdp_share`: what a Remote Desktop computer may use of this device, five booleans:
  `clipboard`, `drives`, `devices`, `usb`, `smartcards`. Missing means the host comes from
  an earlier version and keeps what that one shared (everything). New hosts always get it.
- `vnc_clipboard`: `off`, `in` (from there to here) or `both`. Missing means: as in the
  settings of the device.

The rule for a lower `schema` is the same as above: a newer device keeps its own values.

The settings behind them (`safety` in the vault: how new SSH servers, imports, RustDesk
without a verified key and so on are handled) belong to the device. They are in a backup,
but never in the shared file, and importing a backup does not change those of the device.
