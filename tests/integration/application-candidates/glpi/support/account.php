<?php
// SPDX-License-Identifier: AGPL-3.0-only

use Glpi\Console\Application;
use Glpi\Kernel\Kernel;
use Symfony\Component\Console\Input\ArrayInput;

$request = json_decode(stream_get_contents(STDIN), true, flags: JSON_THROW_ON_ERROR);
require '/var/www/glpi/vendor/autoload.php';
$kernel = new Kernel();
if (GLPI_VERSION !== $request['version']) {
    throw new RuntimeException('La version de GLPI ne correspond pas à la version attendue.');
}

if ($request['action'] === 'install') {
    // Pass the database password to GLPI's installer in memory. The image's
    // automatic installation passes it to PHP on the process command line.
    $app = new Application($kernel);
    $app->setAutoExit(false);
    $result = $app->run(new ArrayInput([
        'command' => 'database:install', '--db-host' => 'db', '--db-port' => '3306',
        '--db-name' => 'app', '--db-user' => 'app', '--db-password' => $request['db_password'],
        '--default-language' => $request['language'], '--no-telemetry' => true,
        '--no-interaction' => true, '--quiet' => true,
    ]));
    if ($result === 0 && !chmod(GLPI_CONFIG_DIR . '/config_db.php', 0600)) {
        throw new RuntimeException('Impossible de protéger la configuration de la base GLPI.');
    }
    exit($result);
}

$kernel->boot();
if (!Update::isDbUpToDate()) {
    throw new RuntimeException('Le schéma de GLPI doit correspondre à la version installée.');
}
if ($request['action'] === 'check') {
    exit(0);
}

mysqli_report(MYSQLI_REPORT_ERROR | MYSQLI_REPORT_STRICT);
$db = new mysqli('db', 'app', $request['db_password'], 'app');
$db->set_charset('utf8mb4');
$db->begin_transaction();
$bootstrap = $request['action'] === 'bootstrap';
$login = $bootstrap ? 'glpi' : $request['login'];
// GLPI seeds profile 4 for the local administrator on the root entity.
$lookup = $db->execute_query('SELECT u.id FROM glpi_users u JOIN glpi_profiles_users p ON u.id = p.users_id
    WHERE u.name = ? AND u.authtype = 1 AND u.is_active = 1 AND u.is_deleted = 0
    AND p.profiles_id = 4 AND p.entities_id = 0 FOR UPDATE', [$login]);
$id = $lookup->fetch_column();
if ($id === false) {
    throw new RuntimeException('Le compte administrateur local de GLPI est introuvable.');
}

$hash = Auth::getPasswordHash($request['password']);
$db->execute_query('UPDATE glpi_users SET password = ?, password_last_update = CURRENT_TIMESTAMP,
    password_forget_token = NULL, password_forget_token_date = NULL WHERE id = ?', [$hash, $id]);
if ($bootstrap) {
    $db->execute_query('UPDATE glpi_users SET name = ?, realname = ?, language = ? WHERE id = ?',
        [$request['login'], $request['name'], $request['language'], $id]);
    $db->execute_query('INSERT INTO glpi_useremails (users_id, is_default, email) VALUES (?, 1, ?)',
        [$id, $request['email']]);
    $db->execute_query("UPDATE glpi_users SET is_active = 0, password = '' WHERE name IN ('post-only', 'tech', 'normal')");
}
$db->commit();
