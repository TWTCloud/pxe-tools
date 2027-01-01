<?php
// SPDX-License-Identifier: AGPL-3.0-only
// Pass secrets to the in-process CLI, keeping them out of the OS argument vector.
$data = json_decode(stream_get_contents(STDIN), true, flags: JSON_THROW_ON_ERROR);
$action = $argv[1];
chdir('/var/www/html');
if ($action === 'profile') {
    define('OC_CONSOLE', 1);
    require '/var/www/html/lib/base.php';
    $user = \OC::$server->getUserManager()->get($data['login']);
    $user->setDisplayName($data['name']);
    $user->setEMailAddress($data['email']);
    $user->setQuota($data['quota']);
    exit;
}
if ($action === 'install') {
    $argv = [
        'occ', 'maintenance:install', '--no-interaction',
        '--database=pgsql', '--database-host=db', '--database-name=app', '--database-user=app',
        '--database-pass='.$data['db_password'],
        '--admin-user='.$data['login'], '--admin-pass='.$data['password'],
    ];
} elseif ($action === 'reset') {
    putenv('OC_PASS='.$data['password']);
    $argv = ['occ', 'user:resetpassword', '--password-from-env', '--no-interaction', $data['login']];
} else {
    exit(1);
}
$_SERVER['argv'] = $argv;
$argc = $_SERVER['argc'] = count($argv);
require '/var/www/html/occ';
