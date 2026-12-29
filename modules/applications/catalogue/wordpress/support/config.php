<?php
// SPDX-License-Identifier: AGPL-3.0-only
define('WP_HOME', getenv('TWT_WORDPRESS_URL'));
define('WP_SITEURL', WP_HOME);
define('FORCE_SSL_ADMIN', true);
define('WP_AUTO_UPDATE_CORE', false);
define('FS_METHOD', 'direct');
if (PHP_SAPI === 'cli') {
    $_SERVER['HTTPS'] = 'on';
    $_SERVER['HTTP_HOST'] = parse_url(WP_HOME, PHP_URL_HOST);
    $_SERVER['REQUEST_URI'] = '/';
}
require __DIR__ . '/wp-config-docker.php';
