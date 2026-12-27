// SPDX-License-Identifier: LGPL-3.0-only

use super::ErrorBox;
use crate::{instance_secrets, setting};
use ring::{
    rand::SystemRandom,
    signature::{EcdsaKeyPair, KeyPair, ECDSA_P256_SHA256_FIXED_SIGNING},
};
use rusqlite::Connection;
use sha2::{Digest, Sha256};

const KEY: &str = "winpe_script_signing_key";
const LIMIT: usize = 16384;

pub(in crate::web) fn load(db: &Connection) -> Result<EcdsaKeyPair, ErrorBox> {
    let document = instance_secrets::open(&setting(db, KEY)?)?;
    EcdsaKeyPair::from_pkcs8(
        &ECDSA_P256_SHA256_FIXED_SIGNING,
        &document,
        &SystemRandom::new(),
    )
    .map_err(|_| "Clé de signature WinPE invalide".into())
}

pub(crate) fn public_key(db: &Connection) -> Result<String, ErrorBox> {
    if setting(db, KEY)?.is_empty() {
        let document =
            EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &SystemRandom::new())
                .map_err(|_| "Création de la clé de signature WinPE impossible")?;
        let stored = instance_secrets::seal(document.as_ref())?;
        db.execute(
            "INSERT INTO settings (key,value) VALUES (?1,?2)
             ON CONFLICT(key) DO UPDATE SET value=excluded.value WHERE settings.value=''",
            (KEY, stored),
        )?;
    }
    let key = load(db)?;
    Ok(key.public_key().as_ref()[1..]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect())
}

pub(in crate::web) fn nonce(operation: &str) -> String {
    Sha256::digest(operation.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

pub(super) fn sign(
    key: &EcdsaKeyPair,
    operation: &str,
    script: String,
) -> Result<Vec<u8>, ErrorBox> {
    let nonce = Sha256::digest(operation.as_bytes());
    if script.is_empty() || script.len() > LIMIT {
        return Err("Taille du script WinPE invalide".into());
    }
    // WinPE reads a fixed r||s signature, then the operation fingerprint and the script.
    let mut envelope = Vec::with_capacity(64 + nonce.len() + script.len());
    envelope.extend([0; 64]);
    envelope.extend(nonce);
    envelope.extend(script.bytes());
    let signature = key
        .sign(&SystemRandom::new(), &envelope[64..])
        .map_err(|_| "Signature du script WinPE impossible")?;
    envelope[..64].copy_from_slice(signature.as_ref());
    Ok(envelope)
}
