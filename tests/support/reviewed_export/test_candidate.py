"""Run with python3 -B tests/support/reviewed_export/test_candidate.py from the candidate checkout."""
from copy import deepcopy
import importlib.util
import os
from pathlib import Path
import sqlite3
import tempfile
from unittest.mock import patch
import candidate as c

ROOT=Path(__file__).resolve().parents[3]
spec=importlib.util.spec_from_file_location('fixture',ROOT/'tests/integration/test_preset_git_name_collision.py')
f=importlib.util.module_from_spec(spec);spec.loader.exec_module(f)
os.environ.update(GIT_ALLOW_PROTOCOL='file',GIT_CONFIG_GLOBAL=os.devnull,GIT_CONFIG_NOSYSTEM='1')
safe=dict.fromkeys('description version_full static_ip static_netmask static_cidr static_gateway static_dns partition_custom_json admin_user_pwhash admin_user_password_cipher admin_user_pubkeys ansible_extra_vars advanced_config_json admin_user_fullname domain pre_wipe_mode_json based_on_machine_id hostname_pattern'.split())
safe.update(name='Fixture',distro='debian',codename='trixie',network_mode='dhcp',partition_mode='default',
            admin_user_login='fixture',admin_user_groups='sudo',root_login_mode='disabled',ansible_role='base',
            pre_wipe_mode='aucun',hostname_random=0,variant='debian')
edit={**safe,'admin_user_login':'fixture2'}
def denied(fn,kind=ValueError):
    try:fn()
    except kind:return
    raise AssertionError('expected refusal')
def open_db(path):
    db=sqlite3.connect(path);db.executescript((ROOT/'app/db/schema.sqlite.sql').read_text());db.executescript(c.SCHEMA);return db
with tempfile.TemporaryDirectory() as temp:
    root=Path(temp).resolve();repo=f.make_origin(root);seed=root/'seed'
    for path,text in zip(c.CLOSURE[1:],['- hosts: all\n  roles: [base]\n','dependencies: [smartd]\n',
                                      '- debug: {msg: base}\n','- debug: {msg: smartd}\n']):
        target=seed/path;target.parent.mkdir(parents=True,exist_ok=True);target.write_text(text)
    f.git(seed,'add','.');f.git(seed,'-c','user.name=Fixture','-c','user.email=f@example.invalid','commit','-qm','Synthetic dependency closure')
    f.git(seed,'push','-q',str(repo),'HEAD:main')
    parent=c.head(repo);deps={p:c.blob(repo,parent,p) for p in c.CLOSURE}
    db=open_db(root/'source.sqlite');sink=open_db(root/'fresh.sqlite')
    keys=','.join(safe);params=','.join('?' for k in safe)
    db.execute(f'INSERT INTO presets({keys}) VALUES({params})',list(safe.values()));db.commit()
    def current():
        db.row_factory=sqlite3.Row
        row=f.worker._preset_sync_payload(db.execute('SELECT * FROM presets').fetchone())
        db.row_factory=None
        return row
    assert current()==safe
    def enqueue(row,explicit=True,rev=parent,old=None):
        return c.validate(db,repo,row,f.worker,explicit,rev,old,deps)
    denied(lambda:enqueue(current()))
    db.execute('UPDATE export_option SET enabled=1');db.commit()
    denied(lambda:enqueue(current()))
    with patch.object(f.worker,'_REVIEWED_PRESET_EXPORTS',(safe,edit)):
        denied(lambda:enqueue(current(),False))
        for k in ('admin_user_pwhash','admin_user_password_cipher','ansible_extra_vars','static_ip',
                  'based_on_machine_id','partition_custom_json','hostname_pattern','unknown_field'):
            denied(lambda:enqueue({**current(),k:'SYNTHETIC-NEVER-EXPORT'}))
        assert db.execute('SELECT count(*) FROM reviewed_exports').fetchone()==(0,)
        a=enqueue(current());assert enqueue(current())==a
        db.execute("UPDATE presets SET admin_user_login='fixture2'");db.commit()
        b=enqueue(current())
        assert db.execute('SELECT state FROM reviewed_exports ORDER BY id').fetchall()==[('pending',),('pending',)]
        denied(lambda:c.publish(db,repo,a,'object'),c.Interrupted)
        assert c.head(repo)==parent
        denied(lambda:c.publish(db,repo,a,'ref'),c.Interrupted)
        first=c.head(repo);assert first!=parent
        assert db.execute('SELECT state,revision FROM reviewed_exports WHERE id=?',(a,)).fetchone()==('pending',None)
        assert c.publish(db,repo,a)==first
        denied(lambda:c.publish(db,repo,b))
        assert db.execute('SELECT state FROM reviewed_exports ORDER BY id').fetchall()==[('saved',),('failed',)]
        old=c.blob(repo,first,c.PATH);second=c.publish(db,repo,enqueue(current(),True,first,old));assert second!=first
    receipt={'name':'Fixture','origin':str(repo),'revision':first,'blobs':{**deps,c.PATH:old}}
    for key in ['revision','origin']:
        bad=deepcopy(receipt);bad[key]='unapproved';denied(lambda:c.import_selected(sink,repo,bad,receipt))
    wrong=deepcopy(receipt);wrong['name']='different'
    denied(lambda:c.import_selected(sink,repo,wrong,wrong))
    missing=deepcopy(receipt);del missing['blobs']['roles/smartd/tasks/main.yml']
    denied(lambda:c.import_selected(sink,repo,missing,missing))
    for key in c.CLOSURE:
        bad=deepcopy(receipt);bad['blobs'][key]='0'*40;denied(lambda:c.import_selected(sink,repo,bad,bad))
    denied(lambda:c.import_selected(sink,repo,receipt,receipt,'sqlite'),c.Interrupted)
    assert sink.execute('SELECT count(*) FROM reviewed_models').fetchone()==(0,)
    assert c.import_selected(sink,repo,receipt,receipt)=='created'
    assert c.import_selected(sink,repo,receipt,receipt)=='unchanged'
    stored=sink.execute('SELECT body,receipt FROM reviewed_models').fetchone()
    assert stored==(c.git(repo,'show',first+':'+c.PATH),c.encode(receipt))
    for sqlite in (db,sink):
        for table in ('machines','machine_events','actions','init_jobs'):
            assert sqlite.execute('SELECT count(*) FROM '+table).fetchone()==(0,)
    for commit in c.git(repo,'rev-list','--all').decode().split():
        for path in c.git(repo,'ls-tree','-r','--name-only',commit).decode().splitlines():
            assert b'SYNTHETIC-NEVER-EXPORT' not in c.git(repo,'show',commit+':'+path)
    print('PASS default/local, explicit pending, object and ref interruption, retry saved, stale competing job failed')
    print('PASS origin/SHA/dependency refusals, rollback before SQLite commit, retry and idempotence, no jobs/actions')
    print('PASS canaries excluded from reachable history; validated revisions',first,second)
