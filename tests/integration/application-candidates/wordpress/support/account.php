<?php
// SPDX-License-Identifier: AGPL-3.0-only
$input = json_decode(stream_get_contents(STDIN), true, 512, JSON_THROW_ON_ERROR);
$action = $input['action'];
if (in_array($action, ['install', 'upgrade'], true)) {
    define('WP_INSTALLING', true);
}
require '/usr/src/wordpress/wp-load.php';
require ABSPATH . 'wp-admin/includes/upgrade.php';

if ($action === 'install') {
    if (is_blog_installed() || !is_email($input['email']) || !validate_username($input['login'])) {
        throw new RuntimeException('Paramètres du premier compte WordPress refusés.');
    }
    add_filter('pre_wp_mail', '__return_true');
    wp_install($input['title'], $input['login'], $input['email'], false, '', $input['password']);
    update_option('home', WP_HOME);
}
if ($action === 'upgrade') {
    wp_upgrade();
}
$expected = preg_replace('/\.0$/', '', $input['version']);
$actual = preg_replace('/\.0$/', '', $wp_version);
if (!is_blog_installed() || $actual !== $expected || (int) get_option('db_version') !== $wp_db_version) {
    throw new RuntimeException('Le cœur et la base WordPress ne sont pas à la version attendue.');
}
if (in_array($action, ['install', 'reset'], true)) {
    $user = get_user_by('login', $input['login']);
    if (!$user || !in_array('administrator', $user->roles, true)) {
        throw new RuntimeException('Le compte WordPress administrateur attendu est introuvable.');
    }
    if ($action === 'reset') {
        wp_set_password($input['password'], $user->ID);
        WP_Session_Tokens::get_instance($user->ID)->destroy_all();
        $user = get_user_by('id', $user->ID);
    }
    if (!wp_check_password($input['password'], $user->user_pass, $user->ID)) {
        throw new RuntimeException('Le mot de passe WordPress n’a pas été appliqué.');
    }
}
