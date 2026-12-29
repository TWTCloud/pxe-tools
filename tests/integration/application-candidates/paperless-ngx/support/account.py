# SPDX-License-Identifier: AGPL-3.0-only
import json
import sys

from django.contrib.auth import get_user_model
from django.contrib.contenttypes.models import ContentType
from django.db import transaction
from documents.models import Document
from paperless.version import __full_version_str__

request = json.load(sys.stdin)
if __full_version_str__ != request['version']:
    raise SystemExit('La version de Paperless-ngx ne correspond pas à la version attendue.')

User = get_user_model()
with transaction.atomic():
    action = request['action']
    if action == 'bootstrap':
        # Use the same lock and installation check as the upstream signup.
        ContentType.objects.select_for_update().get(app_label=User._meta.app_label, model=User._meta.model_name)
        existing_accounts = User.objects.exclude(username__in=['consumer', 'AnonymousUser'])
        if existing_accounts.exists() or Document.global_objects.exists():
            raise SystemExit('Le premier compte Paperless-ngx exige une base sans compte ni document existant.')
        user = User.objects.create_superuser(
            username=request['login'], email=request['email'],
            password=request['password'], first_name=request['name'],
        )
        if not user.check_password(request['password']):
            raise SystemExit('Le mot de passe du premier compte Paperless-ngx est inutilisable.')
    elif action == 'reset':
        user = User.objects.select_for_update().get(username=request['login'], is_active=True, is_superuser=True)
        user.set_password(request['password'])
        user.save(update_fields=['password'])
    elif action != 'check':
        raise SystemExit('Action Paperless-ngx inconnue.')
