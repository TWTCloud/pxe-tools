#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-only
# The official entry point invokes these clients with -p and -e.
# The functions receive those arguments in Bash and pass credentials via the
# environment and SQL via stdin before launching an external process.
sql_client() {
    local client="$1" argument query=''
    shift
    local -a arguments=()
    while (($#)); do
        argument="$1"
        shift
        case "$argument" in
            -p*) ;;
            -e) query="$1"; shift ;;
            *) arguments+=("$argument") ;;
        esac
    done
    if [[ -n "$query" ]]; then
        MYSQL_PWD="$DOLI_DB_PASSWORD" command "$client" "${arguments[@]}" <<< "$query;"
    else
        MYSQL_PWD="$DOLI_DB_PASSWORD" command "$client" "${arguments[@]}"
    fi
}

mysql() { sql_client mysql "$@"; }
mysqldump() { sql_client mysqldump "$@"; }

source /usr/local/bin/docker-run.sh "$@"
