<?php
// SPDX-License-Identifier: AGPL-3.0-only
$twtAccountRequest = json_decode(stream_get_contents(STDIN), true, 512, JSON_THROW_ON_ERROR);
if (in_array($twtAccountRequest['action'], ['install', 'upgrade'], true)) {
    define('WP_INSTALLING', true);
}
require '/usr/src/wordpress/wp-load.php';
require ABSPATH . 'wp-admin/includes/upgrade.php';

// The WordPress bootstrap uses the global scope and may unset common variables.
$operation = $twtAccountRequest['action'];
if ($operation === 'install') {
    if (is_blog_installed() || !is_email($twtAccountRequest['email']) || !validate_username($twtAccountRequest['login'])) {
        throw new RuntimeException('Paramètres du premier compte WordPress refusés.');
    }
    add_filter('pre_wp_mail', '__return_true');
    wp_install(
        $twtAccountRequest['title'],
        $twtAccountRequest['login'],
        $twtAccountRequest['email'],
        false,
        '',
        $twtAccountRequest['password']
    );
    update_option('home', WP_HOME);
}
if ($operation === 'upgrade') {
    wp_upgrade();
}
$expected = preg_replace('/\.0$/', '', $twtAccountRequest['version']);
$actual = preg_replace('/\.0$/', '', $wp_version);
$installed = is_blog_installed();
$coreMatches = $actual === $expected;
$schemaMatches = $installed && (int) get_option('db_version') === $wp_db_version;
if (!$installed || !$coreMatches || !$schemaMatches) {
    throw new RuntimeException(sprintf(
        'Contrôle WordPress en échec (site initialisé %d, version du cœur conforme %d, schéma de la base conforme %d).',
        $installed,
        $coreMatches,
        $schemaMatches
    ));
}
if (in_array($operation, ['install', 'reset'], true)) {
    $user = get_user_by('login', $twtAccountRequest['login']);
    if (!$user || !in_array('administrator', $user->roles, true)) {
        throw new RuntimeException('Le compte WordPress administrateur attendu est introuvable.');
    }
    if ($operation === 'reset') {
        wp_set_password($twtAccountRequest['password'], $user->ID);
        WP_Session_Tokens::get_instance($user->ID)->destroy_all();
        $user = get_user_by('id', $user->ID);
    }
    if (!wp_check_password($twtAccountRequest['password'], $user->user_pass, $user->ID)) {
        throw new RuntimeException('Le mot de passe WordPress n’a pas été appliqué.');
    }
}
