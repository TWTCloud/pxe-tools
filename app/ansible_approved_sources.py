# SPDX-License-Identifier: LGPL-3.0-only
"""Read the action's approved Ansible closure and materialize it without Git."""
from contextlib import contextmanager
from hashlib import sha256
import json
import os
from pathlib import Path
import re
import tempfile

MARKER = '_approved_ansible_source'
MAX_RECEIPT_BYTES = 2 * 1024 * 1024
_PATH = re.compile(r'[A-Za-z0-9_-][A-Za-z0-9_.-]*(?:/[A-Za-z0-9_-][A-Za-z0-9_.-]*)*')
_COMMIT = re.compile(r'(?:[a-f0-9]{40}|[a-f0-9]{64})')


def _digest(data):
    return sha256(data).hexdigest()


def _unique_pairs(pairs):
    result = dict(pairs)
    if len(result) != len(pairs):
        raise ValueError('Duplicate receipt field')
    return result


def _receipt(raw, role):
    receipt = json.loads(raw, object_pairs_hook=_unique_pairs)
    if (not isinstance(receipt, dict) or type(receipt.get('schema_version')) is not int
            or receipt['schema_version'] != 1 or receipt.get('role') != role):
        raise ValueError('Invalid receipt version or role')
    revisions = receipt.get('revisions')
    if (not isinstance(revisions, dict) or set(revisions) not in ({'Config'}, {'Config', 'Infra'})
            or any(not isinstance(sha, str) or not _COMMIT.fullmatch(sha) for sha in revisions.values())):
        raise ValueError('Invalid approved revisions')
    playbook, files = receipt.get('playbook'), receipt.get('files')
    if (not isinstance(files, dict) or not 1 <= len(files) <= 256
            or not isinstance(playbook, str) or playbook not in files
            or not playbook.endswith(('.yml', '.yaml'))):
        raise ValueError('Invalid approved playbook or file list')
    content = {}
    for path, entry in files.items():
        if (len(path) > 250 or not _PATH.fullmatch(path)
                or not isinstance(entry, dict) or set(entry) != {'content', 'sha256'}
                or not isinstance(entry['content'], str)):
            raise ValueError('Invalid approved file')
        data = entry['content'].encode('utf-8')
        if _digest(data) != entry['sha256']:
            raise ValueError('Approved file digest mismatch')
        content[path] = data
    for path in content:
        if any(str(parent) in content for parent in Path(path).parents):
            raise ValueError('Conflicting approved file paths')
    return playbook, content


def approval_required(db):
    setting = db.execute("SELECT value FROM settings WHERE key='ansible_approved_sources'").fetchone()
    return setting is not None and setting[0] == 'on'


class UnapprovedVariables(ValueError):
    """Extra variables Ansible would receive without an administrator's approval."""


def _no_ansible_type(fields):
    if any(key.startswith('__ansible') for key in fields):
        raise UnapprovedVariables('Unapproved variables')
    return fields


def executed_variables(variables):
    """What -e receives in an approved run: the approved JSON object, written again.

    Ansible reads a text with its own JSON types (the `__ansible*` keys) and reads it as YAML
    when they fail, so the same bytes can mean something else than what the administrator read.
    A plain JSON object in ASCII has one meaning."""
    variables = (variables or '').strip()
    if not variables:
        return ''
    data = json.loads(variables)
    if not isinstance(data, dict):
        raise UnapprovedVariables('Unapproved variables')
    text = json.dumps(data)
    json.loads(text, object_hook=_no_ansible_type)
    return text


def require_approved_variables(db, role, variables):
    """Extra variables reach Ansible next to the approved files and can change what runs:
    an administrator approves their exact text, role by role. The console writes the setting."""
    variables = variables.strip() if isinstance(variables, str) else variables
    if not variables:
        return
    if not isinstance(variables, str):
        raise UnapprovedVariables('Unapproved variables')
    key = 'ansible_approved_variables:' + _digest(f'{role}\0{variables}'.encode('utf-8'))
    row = db.execute('SELECT value FROM settings WHERE key=?', (key,)).fetchone()
    if row is None or row[0] != variables:
        raise UnapprovedVariables('Unapproved variables')
    executed_variables(variables)  # refuse now what could not be handed to -e


def standing_workspace(db, role, current, variables):
    """Approved files of a run bound to no installation, such as a redeploy.

    The rule of scheduling an installation applies: the administrator's approval of
    the role must still be what the repository holds (`current`, from
    repository_scope.approved_sources)."""
    row = db.execute("SELECT value FROM settings WHERE key=?", (f'ansible_approved_source:{role}',)).fetchone()
    raw = row[0] if row else None
    if not isinstance(raw, str) or len(raw.encode('utf-8')) > MAX_RECEIPT_BYTES:
        raise ValueError('Approval missing')
    playbook, content = _receipt(raw, role)
    receipt = json.loads(raw)
    if (receipt['revisions'] != {'Config': current['revision']} or receipt['files'] != current['files']
            or playbook != current['playbooks'].get(role)):
        raise ValueError('Approval no longer matches the repository')
    require_approved_variables(db, role, variables)
    return playbook, content


def explicit_inventory(checkout):
    """Approved files carry no inventory: the deployment names one, outside the checkout.

    Ansible loads the group_vars and host_vars next to an inventory and runs an
    executable one: taken from the repository, none of it would be approved."""
    inventory = os.environ.get('ANSIBLE_INVENTORY', '')
    if not os.path.isabs(inventory) or not os.path.isfile(inventory):
        return False
    root = os.path.realpath(checkout)
    # The directory named and the file reached: either one inside the checkout is enough.
    return all(os.path.commonpath((root, os.path.realpath(path))) != root
               for path in (inventory, os.path.dirname(inventory)))


def approved_environment(env, directory):
    """The inventory is deployment configuration. Do not inherit repository
    paths, plug-in paths or a mutable Ansible config."""
    env = {key: value for key, value in env.items()
           if not key.startswith('ANSIBLE_') or key in {
               'ANSIBLE_INVENTORY', 'ANSIBLE_HOST_KEY_CHECKING', 'ANSIBLE_VAULT_PASSWORD_FILE'}}
    env.update(ANSIBLE_CONFIG=os.path.join(directory, '.pxe-ansible.cfg'),
               ANSIBLE_ROLES_PATH=os.path.join(directory, 'roles'))
    return env


def approved_workspace(db, job, plan, role, *, install_status="pending"):
    """Return None only for a job with no approved-source requirement."""
    required = approval_required(db)
    action = job.get('action_id')
    table = db.execute("SELECT 1 FROM sqlite_master WHERE type='table' AND name='ansible_action_sources'").fetchone()
    row = None
    if table is not None and action is not None:
        row = db.execute(
            '''SELECT s.receipt,s.digest,s.machine_id,a.machine_id,a.type,a.status,
                      i.machine_id,i.ansible_status,m.hostname,m.install_config_json
               FROM ansible_action_sources s JOIN actions a ON a.id=s.action_id
               JOIN installations i ON i.action_id=a.id JOIN machines m ON m.id=i.machine_id
               WHERE s.action_id=? AND i.id=?''',
            (action, job['install_id']),
        ).fetchone()
    if not required and MARKER not in plan and row is None:
        return None
    if not required or row is None:
        raise ValueError('Approved source disabled or missing')
    raw, digest, bound, action_machine, kind, status, install_machine, saved_status, hostname, saved = row
    if (bound != job['machine_id'] or action_machine != bound or install_machine != bound
            or plan.get('_pending_action_id') != action or hostname != job['hostname']
            or saved != job['install_config_json'] or kind not in ('install_only', 'reinstall')
            or status not in ('pending', 'running') or saved_status != install_status):
        raise ValueError('Approved source target mismatch')
    if (not isinstance(raw, str) or len(raw.encode('utf-8')) > MAX_RECEIPT_BYTES
            or digest != plan.get(MARKER) or _digest(raw.encode('utf-8')) != digest):
        raise ValueError('Approved receipt digest mismatch')
    require_approved_variables(db, role, job.get('ansible_extra_vars'))
    return _receipt(raw, role)


@contextmanager
def materialize(workspace, uid, gid):
    """Keep approved source files readable only by the launch identity."""
    playbook, files = workspace
    with tempfile.TemporaryDirectory(prefix='pxe-ansible-approved-') as name:
        root = Path(name)
        for path, data in files.items():
            dest = root / path
            dest.parent.mkdir(parents=True, exist_ok=True)
            with dest.open("xb") as file:
                file.write(data)
        (root / ".pxe-ansible.cfg").write_text("[defaults]\n", encoding="utf-8")
        # Root remains the owner when launching as the dedicated worker user.
        # Only the owning group can read/traverse, and it cannot rewrite bytes.
        for node in (*root.rglob('*'), root):
            if os.getegid() != gid:
                os.chown(node, -1, gid)
            node.chmod(0o750 if node.is_dir() else 0o440)
        yield str(root), playbook
