"""File-only synthetic contract. Separate from application routes and production policy."""
import json
from pathlib import Path
import subprocess

FIELDS = ('name', 'distro', 'codename', 'variant', 'network_mode', 'partition_mode',
          'admin_user_login', 'root_login_mode', 'ansible_role')
PATH = 'presets/fixture.json'
PROFILE = 'profile.json'
PLAY = 'playbooks/base.yml'
CLOSURE = (PROFILE, PLAY, 'roles/base/meta/main.yml', 'roles/base/tasks/main.yml',
           'roles/smartd/tasks/main.yml')
SCHEMA = """
CREATE TABLE IF NOT EXISTS export_option(enabled INTEGER NOT NULL CHECK(enabled IN (0,1)));
INSERT INTO export_option SELECT 0 WHERE NOT EXISTS (SELECT 1 FROM export_option);
CREATE TABLE IF NOT EXISTS reviewed_exports(id INTEGER PRIMARY KEY,origin TEXT NOT NULL,
 parent TEXT NOT NULL, parent_blob TEXT, manifest TEXT NOT NULL, body BLOB NOT NULL,
 state TEXT NOT NULL, revision TEXT, UNIQUE(origin,parent,body));
CREATE TABLE IF NOT EXISTS reviewed_models(name TEXT PRIMARY KEY,body BLOB NOT NULL,
 receipt TEXT NOT NULL);
"""
class Refused(ValueError): pass
class Interrupted(RuntimeError): pass
def require(value):
    if not value: raise Refused('Review mismatch; operation refused')

def git(repo,*args,data=None):
    return subprocess.run(['git','--git-dir',str(repo),*args],input=data,check=True,capture_output=True).stdout

def head(repo):
    return git(repo,'rev-parse','refs/heads/main').decode().strip()

def blob(repo,rev,path):
    lines=git(repo,'ls-tree',rev,'--',path).splitlines()
    if not lines:return None
    require(len(lines)==1)
    meta,actual=lines[0].split(b'\t')
    mode,kind,oid=meta.split()
    require(mode==b'100644' and kind==b'blob' and actual.decode()==path)
    return oid.decode()

def encode(obj):
    return json.dumps(obj,sort_keys=True,separators=(',',':')).encode()

def validate(db, repo, row, worker, explicit, parent, expected_blob, deps):
    require(explicit)
    # Full, typed equality against externally supplied synthetic examples. No DB row may approve itself.
    worker._check_preset_export(row)
    require(row['root_login_mode']=='disabled' and row['ansible_role']=='base')
    require(set(deps)==set(CLOSURE) and all(blob(repo,parent,p)==oid for p,oid in deps.items()))
    require(head(repo)==parent and blob(repo,parent,PATH)==expected_blob)
    source=json.loads(git(repo,'show',parent+':'+PROFILE))
    require(source['playbooks'].get(row['ansible_role'])==PLAY)
    if expected_blob:
        contents = git(repo,'cat-file','blob',expected_blob)
        worker._check_preset_file_name(PATH, worker._preset_file_name(contents), row['name'])
    body=encode({key:row[key] for key in FIELDS})
    with db:
        db.execute("BEGIN IMMEDIATE")
        require(db.execute("SELECT enabled FROM export_option").fetchone()[0] == 1)
        prior = db.execute("SELECT id,manifest,parent_blob FROM reviewed_exports WHERE origin=? AND parent=? AND body=?",
                           (str(repo.resolve()),parent,body)).fetchone()
        if prior:
            require(prior[1:]==(encode(deps),expected_blob))
            return prior[0]
        return db.execute("INSERT INTO reviewed_exports(origin,parent,parent_blob,manifest,body,state) VALUES(?,?,?,?,?,'pending') RETURNING id",
                          (str(repo.resolve()),parent,expected_blob,encode(deps),body)).fetchone()[0]

def pin_commit(repo,parent,body):
    import tempfile,os
    # Private temporary index. Does not stage a working tree or inherit local unpublished commits.
    with tempfile.TemporaryDirectory() as tmp:
        env={**os.environ,'GIT_INDEX_FILE':str(Path(tmp)/'index'),'GIT_AUTHOR_NAME':'Fixture',
             'GIT_AUTHOR_EMAIL':'fixture@example.invalid','GIT_COMMITTER_NAME':'Fixture',
             'GIT_COMMITTER_EMAIL':'fixture@example.invalid'}
        # Deterministic retries from a persisted parent and body.
        stamp=git(repo,'show','-s','--format=%at',parent).decode().strip()+' +0000'
        env.update(GIT_AUTHOR_DATE=stamp,GIT_COMMITTER_DATE=stamp)
        def run(*args,data=None):
            return subprocess.run(['git','--git-dir',str(repo),*args],env=env,input=data,capture_output=True,check=True).stdout.decode().strip()
        run('read-tree',parent)
        data_oid=run('hash-object','-w','--stdin',data=body)
        run('update-index','--add','--cacheinfo','100644',data_oid,PATH)
        tree=run('write-tree')
        return run('commit-tree',tree,'-p',parent,data=b'Explicitly reviewed fixture model\n')

def publish(db,repo,job,stop=None):
    origin,parent,body,state,stored=db.execute('SELECT origin,parent,body,state,revision FROM reviewed_exports WHERE id=?',(job,)).fetchone()
    require(origin==str(repo.resolve()) and state in ('pending','saved'))
    if state=='pending':
        require(db.execute('SELECT enabled FROM export_option').fetchone()[0]==1)
    revision=pin_commit(repo,parent,body)
    if stop=='object':raise Interrupted()
    if state=='saved':
        require(stored==revision)
        return stored
    if head(repo)!=revision:
        try:git(repo,'update-ref','refs/heads/main',revision,parent)
        except subprocess.CalledProcessError:
            # Another process may have finished this SAME job or advanced after it.
            landed=subprocess.run(['git','--git-dir',str(repo),'merge-base','--is-ancestor',revision,head(repo)],capture_output=True)
            if landed.returncode!=0:
                with db:db.execute("UPDATE reviewed_exports SET state='failed' WHERE id=? AND state='pending'",(job,))
                raise Refused('Concurrent change')
    if stop=='ref':raise Interrupted()
    with db:db.execute("UPDATE reviewed_exports SET revision=?,state='saved' WHERE id=? AND state='pending'",(revision,job))
    return revision

def import_selected(db,repo,receipt,approved,stop=None):
    require(receipt==approved and receipt['origin']==str(repo.resolve()))
    rev=receipt['revision']
    require(set(receipt['blobs'])=={PATH,*CLOSURE})
    for path,oid in receipt['blobs'].items():
        require(blob(repo,rev,path)==oid)
    raw=git(repo,'show',rev+':'+PATH)
    model=json.loads(raw)
    require(set(model)==set(FIELDS) and model['name']==receipt['name'] and model['ansible_role']=='base')
    require(json.loads(git(repo,'show',rev+':'+PROFILE))['playbooks'][model['ansible_role']]==PLAY)
    with db:
        prior=db.execute('SELECT body,receipt FROM reviewed_models WHERE name=?',(model['name'],)).fetchone()
        pair=(raw,encode(receipt))
        if prior:
            require(prior==pair)
            return 'unchanged'
        db.execute('INSERT INTO reviewed_models VALUES(?,?,?)',(model['name'],*pair))
        if stop=='sqlite':raise Interrupted()
    return 'created'
