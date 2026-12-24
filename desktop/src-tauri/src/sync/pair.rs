// Giving the account key to another computer over a server that may lie.
//
// This is the "short authentication string" exchange that ZRTP (RFC 6189) and Bluetooth's Numeric Comparison use: an X25519
// key agreement whose result the person checks with a short code. A server in the middle can agree on a key with each side,
// but then the two sides have different codes. It could try keys until the codes are the same, so the new computer first
// sends only a hash of its key (the commitment) and shows the key after it has the other one: whoever is in the middle must
// choose before it can compute a code. It has one chance in a million, once each time the person starts, and a miss shows.
//
//   new computer                    server                    computer with the key
//   commit = hash(N)        ──────────▶
//                                              ──────────▶    (makes O)
//                           ◀──────────  answer = O
//   reveal = N              ──────────▶        ──────────▶    checks hash(N) = commit
//   shows the first code                                      the person types it: it must match, else nothing is sent
//                           ◀──────────  key = the account key, locked with the agreed key
//   the person types it: must match                           shows the second code
//
// Both codes are typed, none is only looked at. The first one keeps the key from a stranger. The second one keeps the new
// computer from taking a key that the server made up, with which the server could read all it would send. The second code
// appears only after the first one was right. Someone who types has three tries for a slip of the finger; the codes stay the
// same, so more tries do not help a server. The keys live in memory only, for ten minutes at most, and are used once.
//
// ring has no password-authenticated exchange (CPace, SPAKE2), which would need one code only, and no arithmetic to build
// one with; we do not build our own.

use std::time::{Duration, Instant};

use ring::agreement::{agree_ephemeral, EphemeralPrivateKey, UnparsedPublicKey, X25519};
use serde_json::{json, Value};
use sha2::{Digest as _, Sha256};

use super::lock::{derive, open, seal, Key, Vault};
use super::{Fault, Net};
use crate::account::{b64url_decode, random_token};
use crate::connectors::oauth::b64url;

const TTL: Duration = Duration::from_secs(600);
const TRIES: u8 = 3;
pub(super) const OVER: &str = "This try is over. Start again on both computers.";
const CHANGED: &str = "The other computer's answer was changed on the way. Nothing was sent. Use the recovery code instead.";

struct Agreed {
    first: String,
    second: String,
    key: Key,
}

/// The codes and the key of one exchange; both sides get the same ones only when both saw the same messages.
fn agree(mine: EphemeralPrivateKey, theirs: &str, said: [&str; 5]) -> Result<Agreed, String> {
    let peer = b64url_decode(theirs).ok_or(CHANGED)?;
    let salt = Sha256::digest(said.join("\n").as_bytes());
    let digits = |k: Key| format!("{:06}", u64::from_be_bytes(k[..8].try_into().unwrap()) % 1_000_000);
    agree_ephemeral(mine, &UnparsedPublicKey::new(&X25519, peer), |shared| Agreed {
        first: digits(derive(shared, &salt, &["practorum-sync/1", "first code"])),
        second: digits(derive(shared, &salt, &["practorum-sync/1", "second code"])),
        key: derive(shared, &salt, &["practorum-sync/1", "pair"]),
    }).map_err(|_| CHANGED.to_string())
}

fn commitment(public: &str) -> String {
    b64url(&Sha256::digest(format!("practorum-sync/1\ncommit\n{public}").as_bytes()))
}

fn keypair() -> Result<(EphemeralPrivateKey, String), String> {
    let no = |_| "no random bytes".to_string();
    let k = EphemeralPrivateKey::generate(&X25519, &ring::rand::SystemRandom::new()).map_err(no)?;
    let public = b64url(k.compute_public_key().map_err(no)?.as_ref());
    Ok((k, public))
}

/// One side of an exchange.
pub(super) struct Pairing {
    new: bool,   // the computer that wants the key
    vault: String,
    id: String,
    commit: String,
    mine: Option<EphemeralPrivateKey>,   // gone once used
    public: String,
    agreed: Option<Agreed>,
    boxed: Option<String>,   // new: the locked key that came
    sent: bool,              // old: the locked key went out
    tries: u8,
    began: Instant,
}

/// What a typed code led to.
#[derive(Debug, PartialEq)]
pub(super) enum Typed {
    Again,
    Sent,
}

impl Pairing {
    /// On the new computer, for the vault that the server names (a false one ends in different codes).
    pub fn ask(net: &dyn Net, vault: &str) -> Result<Pairing, Fault> {
        let (mine, public) = keypair()?;
        let p = Pairing { new: true, id: random_token()?, commit: commitment(&public), mine: Some(mine), public, ..Pairing::blank(vault) };
        p.post(net, "commit", &p.commit)?;
        Ok(p)
    }

    /// On a computer that has the key; it answers the next one that asks.
    pub fn offer(vault: &str) -> Pairing {
        Pairing::blank(vault)
    }

    fn blank(vault: &str) -> Pairing {
        Pairing { new: false, vault: vault.into(), id: String::new(), commit: String::new(), mine: None, public: String::new(), agreed: None,
                  boxed: None, sent: false, tries: TRIES, began: Instant::now() }
    }

    fn post(&self, net: &dyn Net, slot: &str, value: &str) -> Result<(), Fault> {
        net.call("POST", "/v1/sync/pair", Some(&json!({ "id": self.id, "slot": slot, "value": value }))).map(|_| ()).map_err(|f| match f { Fault::Is("missing") => OVER.to_string().into(), f => f })
    }

    fn agree(&mut self, theirs: &str, said: [&str; 5]) -> Result<(), String> {
        self.agreed = Some(agree(self.mine.take().ok_or(OVER)?, theirs, said)?);
        Ok(())
    }

    /// Reads the mailbox and does the next step.
    pub fn step(&mut self, net: &dyn Net) -> Result<(), Fault> {
        if self.began.elapsed() > TTL {
            return Err(OVER.to_string().into());
        }
        let m = net.call("GET", "/v1/sync/pair", None)?;
        let said = |k: &str| m[k].as_str().unwrap_or("").to_string();
        let (id, commit, answer, reveal, key) = (said("id"), said("commit"), said("answer"), said("reveal"), said("key"));
        if !self.id.is_empty() && id != self.id {
            return Err(OVER.to_string().into());
        }
        let vault = self.vault.clone();
        if self.new {
            if self.mine.is_some() && !answer.is_empty() {
                let public = self.public.clone();
                self.agree(&answer, [&vault, &id, &self.commit.clone(), &answer, &public])?;
            }
            if self.agreed.is_some() && reveal.is_empty() {   // again when the last try did not arrive
                self.post(net, "reveal", &self.public)?;
            }
            if self.boxed.is_none() && self.agreed.is_some() && !key.is_empty() {
                self.boxed = Some(key);
            }
        } else if self.id.is_empty() {
            if !commit.is_empty() && answer.is_empty() {
                let (mine, public) = keypair()?;
                (self.id, self.commit, self.mine, self.public) = (id, commit, Some(mine), public);
                self.post(net, "answer", &self.public)?;
            }
        } else if answer.is_empty() {   // the last try did not arrive
            self.post(net, "answer", &self.public)?;
        } else if self.mine.is_some() && !reveal.is_empty() {
            if commitment(&reveal) != self.commit {
                return Err(CHANGED.to_string().into());
            }
            let public = self.public.clone();
            self.agree(&reveal, [&vault, &id, &self.commit.clone(), &public, &reveal])?;
        }
        Ok(())
    }

    /// What the screen shows: `wait` for the other computer, `show` a code, `type` the other one's.
    pub fn view(&self) -> Value {
        let (stage, code) = match &self.agreed {
            None => ("wait", None),
            Some(a) if self.new => if self.boxed.is_some() { ("type", None) } else { ("show", Some(&a.first)) },
            Some(a) => if self.sent { ("show", Some(&a.second)) } else { ("type", None) },
        };
        json!({ "new": self.new, "stage": stage, "code": code, "tries": self.tries })
    }

    fn right(&mut self, typed: &str) -> Result<bool, Fault> {
        let digits: String = typed.chars().filter(char::is_ascii_digit).collect();
        let a = self.agreed.as_ref().ok_or(OVER.to_string())?;
        if digits == if self.new { &a.second } else { &a.first }.as_str() {
            return Ok(true);
        }
        self.tries = self.tries.saturating_sub(1);
        if self.tries == 0 {
            return Err("The codes are not the same, so nothing was sent. Start again on both computers, or use the recovery code.".to_string().into());
        }
        Ok(false)
    }

    /// On the computer with the key: the code that the new one shows. Only a right one sends the key.
    pub fn give(&mut self, net: &dyn Net, typed: &str, vault: &Vault, n: u64, h: &str) -> Result<Typed, Fault> {
        if self.new || self.sent {
            return Err(OVER.to_string().into());
        }
        if !self.right(typed)? {
            return Ok(Typed::Again);
        }
        if self.boxed.is_none() {   // the same one when it is sent again: the answer to the first may be lost, and a new one is out of turn
            self.boxed = Some(seal(&self.agreed.as_ref().unwrap().key, &["practorum-sync/1", &self.vault, "pair"], vault.carry(n, h).as_bytes())?);
        }
        self.post(net, "key", self.boxed.as_ref().unwrap())?;
        self.sent = true;
        Ok(Typed::Sent)
    }

    /// On the new computer: the second code. None: a wrong one, try again.
    pub fn take(&mut self, typed: &str) -> Result<Option<(Vault, u64, String)>, Fault> {
        let Some(boxed) = self.boxed.clone().filter(|_| self.new) else { return Err(OVER.to_string().into()) };
        if !self.right(typed)? {
            return Ok(None);
        }
        open(&self.agreed.as_ref().unwrap().key, &["practorum-sync/1", &self.vault, "pair"], &boxed)
            .and_then(|plain| Vault::carried(&self.vault, &plain)).map(Some).ok_or_else(|| CHANGED.to_string().into())
    }
}
