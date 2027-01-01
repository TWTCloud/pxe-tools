<?php
// SPDX-License-Identifier: AGPL-3.0-only
$data = json_decode(stream_get_contents(STDIN), true, flags: JSON_THROW_ON_ERROR);
$db = new PDO('mysql:host=db;dbname=app;charset=utf8mb4', 'app', getenv('DOLI_DB_PASSWORD'));
$admin = $db->prepare('SELECT rowid FROM llx_user WHERE login = ? AND admin = 1 AND statut = 1');
$admin->execute([$data['login']]);
$id = $admin->fetchColumn();
if (!$id || !is_file('/var/www/documents/install.lock') || is_file('/var/www/documents/upgrade.unlock')) {
    exit(1);
}
if ($data['action'] === 'check') {
    [$major, $minor] = explode('.', $data['version']);
    $versions = $db->query("SELECT value FROM llx_const WHERE entity = 0 AND
        name IN ('MAIN_VERSION_LAST_INSTALL', 'MAIN_VERSION_LAST_UPGRADE')")->fetchAll(PDO::FETCH_COLUMN);
    foreach ($versions as $version) {
        if (version_compare($version, "$major.$minor.0", '>=')) {
            exit(0);
        }
    }
    exit(1);
}
$db->beginTransaction();
$hash = password_hash($data['password'], PASSWORD_BCRYPT);
$db->prepare("UPDATE llx_user SET pass_crypted = ?, pass = '' WHERE rowid = ?")->execute([$hash, $id]);
if ($data['action'] === 'profile') {
    $db->prepare('UPDATE llx_user SET lastname = ?, email = ? WHERE rowid = ?')
        ->execute([$data['name'], $data['email'], $id]);
    $db->prepare("UPDATE llx_const SET value = ? WHERE name = 'MAIN_LANG_DEFAULT' AND entity = 1")
        ->execute([$data['language']]);
    // The image initially writes an MD5 hash. Activate Dolibarr's native password_hash.
    $db->exec("INSERT INTO llx_const (name, value, type, visible, entity)
        VALUES ('MAIN_SECURITY_HASH_ALGO', 'password_hash', 'chaine', 0, 1)
        ON DUPLICATE KEY UPDATE value = 'password_hash'");
}
$db->commit();
