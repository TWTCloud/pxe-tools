#!/usr/bin/env bash
set -euo pipefail

# This runner writes only to disposable /etc, /tmp and the test workspace.
[[ -f /.dockerenv && ! -e /etc/pxe-tools/db.conf && ! -L /etc/pxe-tools/db.conf ]] || {
  echo 'A disposable container without appliance configuration is required.' >&2
  exit 1
}
export PXE_APP_DIR="$PWD/app" PYTHONDONTWRITEBYTECODE=1

echo '::group::Every test file is run by CI or listed as VM or obsolete'
python3 tests/ci/check-test-inventory.py
python3 tests/unit/test_console_visual_base.py
echo '::endgroup::'

echo '::group::Product name'
python3 tests/ci/check-product-name.py
echo '::endgroup::'

echo '::group::First boot and master key preservation'
python3 tests/test_master_key_bootstrap.py
echo '::endgroup::'

echo '::group::Encrypted offline recovery and standby restore'
PXE_OFFLINE_RECOVERY_TEST=1 python3 tests/integration/test_offline_recovery_archive.py
PXE_RECOVERY_ASSET_TEST=1 python3 tests/integration/test_recovery_asset_trees.py
python3 tests/unit/test_prune_package_cache.py
echo '::endgroup::'

echo '::group::Read-only overview and authenticated HTTP'
php tests/unit/test_overview.php
python3 tests/integration/test_overview_http.py
echo '::endgroup::'

echo '::group::Shared device terminology'
php tests/unit/test_device_terminology.php
python3 tests/integration/test_device_terminology_http.py
echo '::endgroup::'

echo '::group::Concurrent image selection and real onboarding HTTP'
php tests/unit/test_wizard_image_race.php
php tests/unit/test_network_onboarding.php
python3 tests/unit/test_port80_diagnostic.py
PXE_NETWORK_ONBOARDING_TEST=1 python3 tests/integration/test_network_onboarding_http.py
PXE_WIZARD_RACE_ISOLATED=1 python3 tests/integration/test_wizard_image_race_http.py
echo '::endgroup::'

echo '::group::CSRF, trusted proxy and HTTP authentication'
bash tests/unit/test_csrf.sh
php tests/unit/test_authentik_proxy.php
python3 tests/integration/test_authentik_http.py
echo '::endgroup::'

echo '::group::External database fail-closed and SQLite worker'
php tests/unit/test_first_visit_database.php
python3 tests/unit/test_empty_setup_database.py
PXE_EXTERNAL_DB_TEST=1 python3 tests/integration/test_external_db_fail_closed.py
PXE_INIT_PATH_TEST=1 python3 tests/integration/test_php_init_sqlite_path_guard.py
PXE_WIZARD_DB_TEST=1 python3 tests/integration/test_wizard_database_support.py
python3 tests/unit/test_worker_database_selection.py
PXE_WORKER_DB_TEST=1 python3 tests/integration/test_worker_database_process.py
python3 tests/integration/test_preset_git_name_collision.py
python3 tests/integration/test_preset_git_confirmation.py
python3 tests/integration/test_ansible_workspace_account.py
echo '::endgroup::'

echo '::group::Debian preseed, signed bootloaders and disk guards'
python3 tests/unit/test_preseed_install_invariants.py
python3 -B tests/unit/test_server_debian_disk_guard.py
php tests/unit/test_ansible_target_user.php
python3 tests/unit/test_ansible_target_user.py
python3 tests/unit/test_ansible_vault_source.py
python3 tests/integration/test_install_callback_authorization.py
python3 tests/integration/test_install_artifact_phase.py
python3 tests/integration/test_first_boot_files.py
python3 tests/integration/test_pxe_agent_callback_authorization.py
python3 tests/integration/test_discovery_identity_conflict.py
python3 tests/unit/test_discovery_wait_window.py
python3 tests/unit/test_discovery_cpu_level.py
python3 tests/unit/test_disktest_parallel.py
python3 tests/unit/test_grub_sbat_distribution.py
python3 tests/unit/test_debian_shim_acquisition.py
python3 tests/unit/test_windows_pxe_evidence.py
python3 tests/unit/test_windows_netboot.py
python3 tests/unit/test_windows_boot_network.py
python3 tests/unit/test_disk_guard.py
python3 tests/unit/test_esp_sync.py
python3 tests/unit/test_rpm_package.py
python3 tests/unit/test_remote_ssh_packaging.py
python3 tests/unit/test_application_engine.py
python3 tests/unit/test_collect_rust_notices.py
echo '::endgroup::'

echo '::group::Signed Debian netboot freshness and integrity'
python3 tests/unit/test_debian_release_freshness.py
python3 tests/unit/test_prepare_release.py
python3 tests/unit/test_apt_channel_keyrings.py
PXE_FRESHNESS_ISOLATED=1 python3 tests/integration/test_debian_netboot_freshness.py
PXE_DOWNLOAD_ISOLATED=1 python3 tests/integration/test_verified_image_publication.py
python3 tests/integration/test_media_kernel_signature.py
python3 tests/unit/test_prototype_debian_netboot_freshness.py
echo '::endgroup::'

echo '::group::Native PXE HTTP interface binding'
python3 tests/unit/test_startup_updates.py
python3 tests/unit/test_atomic_publish.py
python3 tests/unit/test_pxe_menu_rows.py
python3 tests/unit/test_native_pxe_http_bind.py
python3 tests/unit/test_network_activation.py
python3 tests/unit/test_root_configuration_files.py
python3 tests/unit/test_alpine_required.py
python3 tests/unit/test_iso_share.py
python3 tests/unit/test_shared_iso.py
python3 tests/unit/test_native_upgrade_lifecycle.py
python3 tests/unit/test_native_nginx_ownership.py
python3 tests/unit/test_native_ownership_provenance.py
python3 tests/unit/test_uninstall_apt.py
python3 tests/unit/test_uninstall_package_caches.py
python3 tests/unit/test_uninstall_legacy.py
python3 -W error::ResourceWarning tests/unit/test_uninstall_residual_purge.py
python3 tests/unit/test_uninstall_account.py
python3 tests/unit/test_uninstall_metadata.py
python3 tests/unit/test_uninstall_persistent_masks.py
python3 -W error::ResourceWarning tests/unit/test_uninstall_roundtrip.py
python3 tests/unit/test_uninstall_recovery_journal.py
python3 -W error::ResourceWarning tests/unit/test_uninstall_recovery.py
python3 -W error::ResourceWarning tests/unit/test_uninstall_worker_recovery.py
python3 tests/integration/test_docker_nginx_activation.py
python3 tests/unit/test_native_worker_keyring.py
python3 tests/unit/test_configure_secure_runtime.py
python3 tests/unit/test_restored_publication_guard.py
python3 tests/unit/test_publish_public_mok.py
python3 tests/unit/test_native_runtime_paths.py
python3 tests/integration/test_native_dnsmasq_private_config.py
python3 tests/unit/test_native_image_path_guard.py
python3 tests/unit/test_announced_image_size.py
python3 tests/unit/test_image_download_limits.py
python3 tests/unit/test_windows_netboot.py
python3 tests/integration/test_native_package_permissions.py
bash tests/integration/test_clean_release_checkout.sh
echo '::endgroup::'

echo '::group::Protected image deletion and crash recovery'
PXE_APPLIANCE_HTTP_FIXTURE_TEST=1 python3 tests/integration/test_appliance_http_fixture.py
PXE_IMAGE_DELETE_TEST=1 python3 tests/integration/test_image_delete_worker.py
PXE_DOCKER_HTTP_TEST=1 python3 tests/integration/test_docker_http_tree.py
echo '::endgroup::'

echo '::group::Concurrent installation log append'
PXE_INSTALL_LOG_ISOLATED=1 python3 tests/integration/test_install_log_concurrency.py
echo '::endgroup::'

echo '::group::Install-log HTTP request under SQLite contention'
PXE_INSTALL_LOG_HTTP_ISOLATED=1 python3 tests/integration/test_install_log_http_contention.py
echo '::endgroup::'

echo '::group::Resume a partial Debian model import (legacy CLI)'
python3 tests/integration/test_partial_model_seed.py -v
echo '::endgroup::'

echo '::group::Optional Ansible package and Vault execution'
python3 tests/unit/test_ansible_runtime_observation.py
python3 tests/integration/test_ansible_runtime.py
python3 tests/integration/test_ansible_module_candidate.py
python3 tests/unit/test_checkpoint_resend.py
python3 tests/unit/test_checkpoint_catalog.py
python3 tests/integration/test_ansible_target_receipt.py
python3 tests/integration/test_ansible_redeploy.py
python3 tests/integration/test_remote_hosts.py
python3 tests/integration/test_windows_ansible_provision.py
echo '::endgroup::'
