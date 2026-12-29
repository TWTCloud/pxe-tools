// SPDX-License-Identifier: AGPL-3.0-only

//! La clé SSH réservée aux serveurs distants, et la lecture des clés d’hôte.

use crate::{instance_secrets, setting};
use base64::{
    engine::general_purpose::{STANDARD, STANDARD_NO_PAD},
    Engine,
};
use ring::signature::{Ed25519KeyPair, KeyPair};
use rusqlite::{params, Connection};
use sha2::{Digest, Sha256};
use std::{fs::File, io::Read};
use zeroize::Zeroizing;

use super::Failure;

/// Clé privée chiffrée par la clé maître, ouverte par le worker pour le compte SSH des serveurs distants.
pub(crate) const PRIVATE: &str = "remote_ssh_key";
const PUBLIC: &str = "remote_ssh_pubkey";
/// Les clés publiques remplacées, une par ligne : un serveur accepte encore la sienne tant que
/// sa préparation n’a pas été relancée.
const REPLACED: &str = "remote_ssh_replaced_pubkeys";
const COMMENT: &str = "pxe-tools-remote";
const HOST_KEY_TYPES: &[&str] = &[
    "ssh-ed25519",
    "ecdsa-sha2-nistp256",
    "ecdsa-sha2-nistp384",
    "ecdsa-sha2-nistp521",
    "ssh-rsa",
];

/// La clé publique à déposer sur les serveurs, vide tant qu’aucun serveur n’a été ajouté.
pub(crate) fn public(db: &Connection) -> rusqlite::Result<String> {
    setting(db, PUBLIC)
}

pub(super) fn create_if_absent(db: &Connection) -> Result<(), Failure> {
    if setting(db, PRIVATE)?.is_empty() {
        create(db)?;
    }
    Ok(())
}

pub(super) fn replace(db: &Connection) -> Result<(), Failure> {
    let replaced = format!("{}{}\n", setting(db, REPLACED)?, public(db)?);
    save(db, REPLACED, &replaced)?;
    create(db)
}

/// Toutes les clés publiques qu’un serveur peut encore accepter, celle en service d’abord.
pub(super) fn issued(db: &Connection) -> rusqlite::Result<String> {
    Ok(format!("{}\n{}", public(db)?, setting(db, REPLACED)?))
}

fn save(db: &Connection, key: &str, value: &str) -> rusqlite::Result<()> {
    db.execute(
        "INSERT INTO settings(key,value) VALUES(?1,?2)
         ON CONFLICT(key) DO UPDATE SET value=excluded.value",
        params![key, value],
    )?;
    Ok(())
}

fn create(db: &Connection) -> Result<(), Failure> {
    let mut seed = Zeroizing::new([0; 32]);
    File::open("/dev/urandom")?.read_exact(seed.as_mut())?;
    let (private, public) = generate(&seed)?;
    save(db, PRIVATE, &instance_secrets::seal(private.as_bytes())?)?;
    save(db, PUBLIC, &public)?;
    Ok(())
}

fn field(output: &mut Vec<u8>, value: &[u8]) {
    output.extend((value.len() as u32).to_be_bytes());
    output.extend(value);
}

/// Format `openssh-key-v1` sans phrase secrète (PROTOCOL.key d’OpenSSH).
fn generate(seed: &[u8; 32]) -> Result<(Zeroizing<String>, String), Failure> {
    let pair = Ed25519KeyPair::from_seed_unchecked(seed)
        .map_err(|_| Failure::from("Création de la clé SSH impossible"))?;
    let point = pair.public_key().as_ref();
    let mut public = Vec::new();
    field(&mut public, b"ssh-ed25519");
    field(&mut public, point);

    // Assez de place dès le départ : une réallocation laisserait une copie du secret en mémoire.
    let mut secret = Zeroizing::new(Vec::with_capacity(256));
    secret.extend([0; 8]); // deux nombres de contrôle identiques, utiles seulement avec une phrase secrète
    field(&mut secret, b"ssh-ed25519");
    field(&mut secret, point);
    secret.extend(64_u32.to_be_bytes());
    secret.extend(seed);
    secret.extend(point);
    field(&mut secret, COMMENT.as_bytes());
    for padding in 1.. {
        if secret.len() % 8 == 0 {
            break;
        }
        secret.push(padding);
    }

    let mut file = Zeroizing::new(Vec::with_capacity(512));
    file.extend(b"openssh-key-v1\0");
    field(&mut file, b"none");
    field(&mut file, b"none");
    field(&mut file, b"");
    file.extend(1_u32.to_be_bytes());
    field(&mut file, &public);
    field(&mut file, &secret);

    let encoded = Zeroizing::new(STANDARD.encode(&*file));
    let mut text = Zeroizing::new(String::with_capacity(1024));
    text.push_str("-----BEGIN OPENSSH PRIVATE KEY-----\n");
    for line in encoded.as_bytes().chunks(70) {
        text.push_str(std::str::from_utf8(line).expect("base64 is ASCII"));
        text.push('\n');
    }
    text.push_str("-----END OPENSSH PRIVATE KEY-----\n");
    Ok((
        text,
        format!("ssh-ed25519 {} {COMMENT}", STANDARD.encode(&public)),
    ))
}

/// L’empreinte d’une clé d’hôte écrite « type base64 », sous la forme qu’affiche OpenSSH.
pub(super) fn fingerprint(key: &str) -> Option<String> {
    let (kind, encoded) = key.split_once(' ')?;
    if !HOST_KEY_TYPES.contains(&kind) || encoded.len() > 3000 {
        return None;
    }
    let blob = STANDARD.decode(encoded).ok()?;
    // Le type annoncé est aussi écrit au début de la clé.
    let length = u32::from_be_bytes(blob.get(..4)?.try_into().ok()?) as usize;
    if blob.get(4..4 + length)? != kind.as_bytes() || (kind == "ssh-ed25519" && blob.len() != 51) {
        return None;
    }
    Some(format!("SHA256:{}", STANDARD_NO_PAD.encode(Sha256::digest(&blob))))
}

pub(super) fn valid_fingerprint(value: &str) -> bool {
    value
        .strip_prefix("SHA256:")
        .filter(|digest| digest.len() == 43)
        .is_some_and(|digest| STANDARD_NO_PAD.decode(digest).is_ok_and(|bytes| bytes.len() == 32))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        os::unix::fs::PermissionsExt,
        process::Command,
    };

    #[test]
    fn openssh_reads_the_generated_key_as_the_stored_public_key() {
        let (private, public) = generate(&[7; 32]).unwrap_or_else(|_| panic!("key"));
        let path = std::env::temp_dir().join(format!("pxe-key-{}", crate::random_token().unwrap()));
        fs::write(&path, private.as_bytes()).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
        let read = Command::new("ssh-keygen").arg("-yf").arg(&path).output();
        let listed = Command::new("ssh-keygen").arg("-lf").arg(&path).output();
        fs::remove_file(&path).unwrap();
        assert_eq!(String::from_utf8(read.unwrap().stdout).unwrap().trim(), public);
        let key = public.strip_suffix(&format!(" {COMMENT}")).unwrap();
        let expected = fingerprint(key).unwrap();
        assert!(valid_fingerprint(&expected));
        assert!(String::from_utf8(listed.unwrap().stdout).unwrap().contains(&expected));
    }

    #[test]
    fn a_host_key_that_is_not_one_has_no_fingerprint() {
        let (_, public) = generate(&[7; 32]).unwrap_or_else(|_| panic!("key"));
        let blob = public.split(' ').nth(1).unwrap();
        for key in [
            "".to_owned(),
            "ssh-ed25519".to_owned(),
            "ssh-ed25519 ".to_owned(),
            format!("ssh-rsa {blob}"),
            format!("ssh-dss {blob}"),
            format!("ssh-ed25519 {}", &blob[..40]),
            format!("ssh-ed25519 {blob} comment"),
            format!("ssh-ed25519  {blob}"),
            format!("ssh-ed25519 {blob}\nssh-ed25519 {blob}"),
        ] {
            assert!(fingerprint(&key).is_none(), "{key:?}");
        }
        for value in ["", "SHA256:", "SHA256:abc", "MD5:00:11", &"A".repeat(50)] {
            assert!(!valid_fingerprint(value), "{value}");
        }
    }
}
