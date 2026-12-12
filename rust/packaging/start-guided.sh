#!/bin/sh
set -eu
if [ "${PXE_SERVICE_MANAGER:-}" = systemd ]; then
    /bin/sh /opt/pxe-tools/init/bootstrap-render-startup.sh --refresh-only
fi
python3 /opt/pxe-tools/scripts/validate-native-runtime.py tls "$TLS_DIR"
export CREDENTIALS_DIRECTORY=/run/pxe-tools-rust-guided
install -d -o root -g www-data -m 0750 "$CREDENTIALS_DIRECTORY"
install -o root -g www-data -m 0440 "$TLS_DIR/cert.pem" "$TLS_DIR/key.pem" "$CREDENTIALS_DIRECTORY/"
setup_code=$(mktemp "$CREDENTIALS_DIRECTORY/.setup-code.XXXXXX")
trap 'rm -f -- "$setup_code"' EXIT
python3 - > "$setup_code" <<'PYTHON'
import secrets

code = f'{secrets.randbelow(10**16):016d}'
print('-'.join(code[i:i+4] for i in range(0, len(code), 4)))
PYTHON
install -o root -g www-data -m 0440 "$setup_code" "$CREDENTIALS_DIRECTORY/setup-code"
rm -f -- "$setup_code"
trap - EXIT
exec /usr/bin/setpriv --reuid=www-data --regid=www-data --init-groups \
    --inh-caps=-all,+net_bind_service --ambient-caps=-all,+net_bind_service \
    --bounding-set=-all,+net_bind_service --no-new-privs \
    /usr/lib/pxe-tools/pxe-tools-rust --serve-guided /etc/pxe-tools/db.conf
