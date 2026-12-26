// SPDX-License-Identifier: LGPL-3.0-only

for (const editor of document.querySelectorAll('[data-debian-configurator]:not([data-correction])')) {
  const form = editor.closest('form');
  const raw = name => form.elements.namedItem(name);
  // Sur la fiche d’un appareil : les seuls disques découverts, l’effacement et l’identité se règlent à part.
  const onDevice = editor.hasAttribute('data-device');
  const object = value => value && typeof value === 'object' && !Array.isArray(value);
  const entries = value => Object.values(value ?? {}).filter(object);
  const words = value => value.trim().split(/[\s,]+/).filter(Boolean);
  const text = value => Array.isArray(value) ? value.join(', ') : (value ?? '');
  const node = (tag, textContent) => {
    const element = document.createElement(tag);
    if (textContent !== undefined) element.textContent = textContent;
    return element;
  };
  const button = (label, action, quiet = true) => {
    const element = node('button', label);
    element.type = 'button';
    if (quiet) element.className = 'button--quiet';
    element.addEventListener('click', action);
    return element;
  };
  let fieldCount = 0;
  const field = (parent, label, value, update, type = 'text', options = []) => {
    const wrapper = node('label');
    wrapper.className = type === 'checkbox' ? 'check-label' : 'field';
    const input = node(options.length ? 'select' : 'input');
    const caption = node('span', label);
    caption.id = 'debian-editor-label-' + ++fieldCount;
    input.setAttribute('aria-labelledby', caption.id);
    if (input.tagName === 'SELECT') {
      for (const [key, label] of options) {
        const item = node('option', label);
        item.value = key;
        input.append(item);
      }
      if (value != null && !options.some(([key]) => String(key) === String(value))) {
        const item = node('option', String(value));
        item.value = value;
        input.append(item);
      }
    } else {
      input.type = type;
      if (type === 'number') input.min = '0';
      if (type === 'text') input.maxLength = 1024;
    }
    if (type === 'checkbox') {
      input.checked = value === true || value === 1 || value === '1';
      wrapper.append(input, caption);
    } else {
      input.value = text(value);
      wrapper.append(caption, input);
    }
    input.addEventListener('input', () => update(
      type === 'checkbox' ? input.checked : type === 'number' ? (input.value === '' ? null : Number(input.value)) : input.value
    ));
    parent.append(wrapper);
    return input;
  };
  const grid = () => {
    const element = node('div');
    element.className = 'debian-fields';
    return element;
  };
  const section = (parent, title, add, label) => {
    const container = node('section');
    container.className = 'debian-editor-section';
    const header = node('header');
    header.append(node('h3', title));
    if (add) header.append(button(label, add));
    container.append(header);
    parent.append(container);
    return container;
  };
  const item = (parent, title, remove) => {
    const details = node('details');
    details.className = 'debian-editor-item';
    const heading = node('summary', title);
    details.append(heading);
    const content = node('div');
    content.className = 'debian-editor-item-body';
    details.append(content);
    parent.append(details);
    if (remove) {
      content.append(button('Retirer', remove));
    }
    return [details, content, heading];
  };

  let inventory = {};
  try {
    inventory = JSON.parse(editor.querySelector('template').content.textContent);
  } catch {
    // The JSON editors remain available if the inventory cannot be read.
  }
  const deviceDisks = entries(inventory.disks).map(record => [record.name, record.label]);
  for (const [id, values] of [['debian-inventory-disks', inventory.disks], ['debian-inventory-nics', inventory.interfaces]]) {
    const list = node('datalist');
    list.id = id;
    for (const record of entries(values)) {
      const value = id.endsWith('disks') ? record.name : record.mac;
      if (!value) continue;
      const option = node('option');
      option.value = id.endsWith('disks') && !value.startsWith('/dev/') ? '/dev/' + value : value;
      option.label = [record.model, record.serial, record.name !== value && record.name,
        record.size_bytes > 0 && Math.floor(record.size_bytes / 1000000) + ' Mo'].filter(Boolean).join(' · ');
      list.append(option);
    }
    editor.append(list);
  }

  const filesystems = [
    ['ext4', 'ext4'], ['ext3', 'ext3'], ['ext2', 'ext2'], ['xfs', 'XFS'], ['swap', 'Swap']
  ];
  const partTypes = [...filesystems, ['efi', 'Partition EFI'], ['biosgrub', 'Amorçage BIOS'],
    ['lvm-pv', 'Volume physique LVM'], ['raid-member', 'Membre RAID']];
  const arrayFields = [
    ['raid_arrays', 'Grappes RAID', 'Ajouter une grappe'],
    ['vgs', 'Groupes de volumes LVM', 'Ajouter un groupe'],
    ['logical_volumes', 'Volumes logiques LVM', 'Ajouter un volume']
  ];
  // Tailles en Mo décimaux, l’unité de la recette.
  const capacities = new Map(entries(inventory.disks)
    .filter(record => record.name && record.size_bytes > 0)
    .map(record => [record.name.startsWith('/dev/') ? record.name : '/dev/' + record.name, Math.floor(record.size_bytes / 1000000)]));
  const amount = value => value < 1000 ? value.toLocaleString('fr-FR') + ' Mo'
    : (value / 1000).toLocaleString('fr-FR', {maximumFractionDigits: 1}) + ' Go';
  const sum = values => values.reduce((total, value) => total + value, 0);
  // Membres minimum et membres porteurs de données, par niveau.
  const raidLevels = {0: [2, n => n], 1: [2, () => 1], 5: [3, n => n - 1], 6: [4, n => n - 2], 10: [4, n => Math.floor(n / 2)]};

  // Estimations affichées pendant la saisie ; le serveur reste seul juge à l’enregistrement.
  function estimate(plan, disks) {
    const sizes = new Map();
    const remaining = disks.map(disk => {
      const capacity = capacities.get(disk.path);
      const partitions = entries(disk.partitions);
      const margin = partitions.some(part => part.fs === 'efi' || part.fs === 'biosgrub') ? 2 : 1;
      const rest = capacity === undefined ? undefined
        : capacity - margin - sum(partitions.map(part => part.fill ? 0 : Number(part.size_mb) || 0));
      for (const part of partitions) {
        sizes.set(part.id, !part.fill ? Number(part.size_mb) || 0 : rest === undefined ? undefined : Math.max(0, rest));
      }
      return rest;
    });
    const known = ids => {
      const values = ids.map(id => sizes.get(id));
      return values.length && values.every(value => value !== undefined) ? values : null;
    };
    const arrays = entries(plan.raid_arrays).map(array => {
      const members = array.members ?? [];
      const [minimum, carriers] = raidLevels[array.level] ?? [0, () => 0];
      const values = members.length >= minimum ? known(members) : null;
      const usable = values ? Math.min(...values) * carriers(members.length) : undefined;
      sizes.set(array.name, usable);
      return {usable, count: members.length, minimum};
    });
    const groups = entries(plan.vgs).map(group => {
      const physical = known(group.pvs ?? []);
      if (!physical) return {};
      const capacity = sum(physical);
      // Un volume « espace restant » ne réserve ici que son minimum.
      const used = sum(entries(plan.logical_volumes).filter(volume => volume.vg === group.name)
        .map(volume => Number(volume.size_mb) || 0));
      return {capacity, free: capacity - used};
    });
    return {remaining, arrays, groups};
  }

  // Disposition de la console précédente : amorçage, /boot, puis LVM sur le reste du disque.
  function lvmPlan(path, uefi) {
    const name = path.slice(path.lastIndexOf('/') + 1);
    const volume = (volumeName, fs, size_mb, more) => ({vg: 'vg_root', name: volumeName, fs, size_mb, fill: false, ...more});
    return {
      target_disks: [path],
      disks: [{path, partitions: [
        uefi ? {id: name + '1', fs: 'efi', size_mb: 512, fill: false, mount: '/boot/efi'}
          : {id: name + '1', fs: 'biosgrub', size_mb: 1, fill: false},
        {id: name + '2', fs: 'ext4', size_mb: 1024, fill: false, mount: '/boot', reserved_pct: 5,
          mount_options: ['noatime', 'nodev', 'nosuid', 'noexec']},
        {id: name + '3', fs: 'lvm-pv', size_mb: 1000, fill: true}
      ]}],
      raid_arrays: [],
      vgs: [{name: 'vg_root', pvs: [name + '3']}],
      logical_volumes: [
        volume('lv_root', 'ext4', 16384, {mount: '/', reserved_pct: 1, mount_options: ['noatime']}),
        volume('lv_swap', 'swap', 3072),
        volume('lv_var', 'ext4', 1000, {mount: '/var', fill: true, reserved_pct: 1,
          mount_options: ['noatime', 'nodev', 'nosuid']})
      ]
    };
  }

  const storage = editor.querySelector('[data-debian-storage]');
  const networkEditor = editor.querySelector('[data-debian-network]');
  const mode = raw('partition_mode');

  function read(name, defaultValue) {
    const value = raw(name)?.value.trim();
    if (!value || value === '[]' || value === 'null') return defaultValue;
    const parsed = JSON.parse(value);
    if (!object(parsed)) throw new Error('Le plan doit être un objet JSON.');
    return parsed;
  }

  function storageEditor(initial = new Set()) {
    storage.replaceChildren();
    storage.hidden = !!mode && mode.value !== 'custom';
    if (storage.hidden) return;
    let plan, wipes, constraints;
    try {
      plan = read('partition_recipe', {});
      wipes = read('wipe_plan', {});
      constraints = read('disk_constraints', {});
    } catch {
      storage.append(node('p', 'Corrigez le format dans les données JSON pour ouvrir l’éditeur.'));
      return;
    }
    const disks = entries(plan.disks);
    const lines = {disks: [], raid_arrays: [], vgs: []};
    const gauge = (parent, key) => {
      const line = node('small');
      lines[key].push(line);
      parent.append(line);
    };
    const show = (line, message, error = false) => {
      if (!line) return;
      line.textContent = message;
      line.hidden = !message;
      line.classList.toggle('field-error', error);
    };
    const refresh = () => {
      const {remaining, arrays, groups} = estimate(plan, disks);
      remaining.forEach((rest, index) => {
        const capacity = capacities.get(disks[index].path);
        const filled = entries(disks[index].partitions).some(part => part.fill);
        if (rest === undefined) show(lines.disks[index], '');
        else if (rest < 0) show(lines.disks[index], `Partitions trop grandes de ${amount(-rest)} pour ce disque de ${amount(capacity)}.`, true);
        else show(lines.disks[index], `Disque de ${amount(capacity)} · ${amount(rest)} ${filled ? 'pour l’espace restant' : 'non attribués'}.`);
      });
      arrays.forEach(({usable, count, minimum}, index) => {
        if (count < minimum) show(lines.raid_arrays[index], `${count} membre(s) : ce niveau en demande au moins ${minimum}.`, true);
        else show(lines.raid_arrays[index], usable === undefined ? '' : `Capacité utile estimée : ${amount(usable)}.`);
      });
      groups.forEach(({capacity, free}, index) => {
        if (capacity === undefined) show(lines.vgs[index], '');
        else if (free < 0) show(lines.vgs[index], `Volumes logiques trop grands de ${amount(-free)} pour ce groupe de ${amount(capacity)}.`, true);
        else show(lines.vgs[index], `${amount(free)} libres sur ${amount(capacity)}.`);
      });
    };
    const save = () => {
      plan.disks = disks;
      plan.target_disks = disks.map(disk => disk.path);
      raw('partition_recipe').value = JSON.stringify(plan, null, 2);
      refresh();
    };
    const redraw = (focus) => {
      const open = new Set([...storage.querySelectorAll('details[open]')].map(row => row.dataset.key));
      if (focus) open.add(focus);
      save();
      storageEditor(open);
      if (focus) [...storage.querySelectorAll('details')].find(row => row.dataset.key === focus)?.querySelector('summary').focus();
    };
    const saveWipes = () => { if (raw('wipe_plan')) raw('wipe_plan').value = JSON.stringify(wipes, null, 2); };
    const saveConstraints = () => {
      if (raw('disk_constraints')) raw('disk_constraints').value = JSON.stringify(constraints, null, 2);
    };
    const freeId = (list, prefix) => {
      let index = 1;
      while (list.includes(prefix + index)) index++;
      return prefix + index;
    };
    const initials = () => disks.flatMap(disk => entries(disk.partitions).map(part => part.id));

    function partitionFields(parent, partition, types) {
      field(parent, 'Système de fichiers', partition.fs ?? 'ext4', value => { partition.fs = value; save(); }, 'text', types);
      field(parent, 'Point de montage', partition.mount, value => { partition.mount = value.trim(); save(); });
      field(parent, 'Taille minimale (Mo)', partition.size_mb, value => { partition.size_mb = value; save(); }, 'number');
      field(parent, 'Réserve (%)', partition.reserved_pct, value => { partition.reserved_pct = value; save(); }, 'number');
      field(parent, 'Options de montage', partition.mount_options, value => { partition.mount_options = words(value); save(); });
      field(parent, 'Utiliser l’espace restant', partition.fill, value => { partition.fill = value; save(); }, 'checkbox');
    }

    const diskSection = section(storage, 'Disques et partitions', () => {
      disks.push({path: '', partitions: []});
      redraw('disk-' + (disks.length - 1));
    }, 'Ajouter un disque');
    if (!disks.length) diskSection.append(node('p', onDevice
      ? 'Ajoutez les disques à partitionner.' : 'Ajoutez les disques à partitionner pour ce modèle.'));
    const planProblem = node('small');
    planProblem.className = 'field-error';
    diskSection.querySelector('header').append(button('Créer un plan LVM', () => {
      const named = disks.filter(disk => disk.path);
      const path = named[0]?.path ?? (capacities.size === 1 ? [...capacities.keys()][0] : '');
      if (disks.length > 1 || !path) {
        planProblem.textContent = onDevice
          ? 'Gardez un seul disque et choisissez-le pour créer un plan LVM.'
          : 'Gardez un seul disque et indiquez son chemin pour créer un plan LVM.';
        return;
      }
      if (disks.some(disk => entries(disk.partitions).length)
        && !confirm(`Remplacer le partitionnement actuel par un plan LVM sur ${path} ?`)) return;
      const next = lvmPlan(path, inventory.boot_mode === 'UEFI');
      Object.assign(plan, next);
      disks.splice(0, disks.length, ...next.disks);
      const boot = raw('opt_bootdev');
      if (boot && !['', 'default'].includes(boot.value)) boot.value = path;
      redraw('disk-0');
    }));
    diskSection.append(planProblem);
    disks.forEach((disk, index) => {
      const key = 'disk-' + index;
      const [details, content, title] = item(diskSection, disk.path || 'Disque à choisir', () => {
        disks.splice(index, 1);
        delete wipes[disk.path];
        delete constraints[disk.path];
        saveWipes();
        saveConstraints();
        redraw();
      });
      details.dataset.key = key;
      details.open = initial.has(key) || disks.length === 1;
      const fields = grid();
      content.append(fields);
      const oldPath = disk.path;
      const absent = disk.path && !deviceDisks.some(([path]) => path === disk.path);
      const choices = onDevice ? [['', 'Choisir un disque'], ...deviceDisks,
        ...(absent ? [[disk.path, disk.path + ' (absent de cet appareil)']] : [])] : [];
      const pathInput = field(fields, onDevice ? 'Disque' : 'Chemin du disque', disk.path, value => {
        const newPath = value.trim();
        if (disk.path !== newPath) {
          if (Object.hasOwn(wipes, disk.path)) {
            const setting = wipes[disk.path];
            delete wipes[disk.path];
            if (newPath.startsWith('/dev/')) wipes[newPath] = setting;
            saveWipes();
          }
          if (Object.hasOwn(constraints, disk.path)) {
            const identity = constraints[disk.path];
            delete constraints[disk.path];
            if (newPath.startsWith('/dev/')) constraints[newPath] = identity;
            saveConstraints();
          }
          disk.path = newPath;
          title.textContent = newPath || 'Disque à choisir';
          save();
        }
      }, 'text', choices);
      if (!onDevice) {
        pathInput.setAttribute('list', 'debian-inventory-disks');
        pathInput.placeholder = '/dev/sda';
        field(fields, 'Effacement avant installation', wipes[oldPath] ?? wipes['*'] ?? 'aucun',
          value => { if ((disk.path ?? '').startsWith('/dev/')) { wipes[disk.path] = value; saveWipes(); } },
          'text', [['aucun', 'Aucun'], ['partial', 'Partiel'], ['full', 'Complet']]);
      }
      if (!onDevice && disks.length === 1 && !entries(plan.raid_arrays).length) {
        field(fields, 'Numéro de série requis (facultatif)', constraints[oldPath]?.serial ?? constraints[oldPath],
          value => {
            if (!(disk.path ?? '').startsWith('/dev/')) return;
            if (value.trim()) constraints[disk.path] = value.trim();
            else delete constraints[disk.path];
            saveConstraints();
          });
      }
      gauge(content, 'disks');
      const partitions = entries(disk.partitions);
      const partitionSection = section(content, 'Partitions', () => {
        disk.partitions = [...partitions, {id: freeId(initials(), 'part'), fs: 'ext4', size_mb: 0, mount: ''}];
        redraw(key + '-part-' + partitions.length);
      }, 'Ajouter une partition');
      partitions.forEach((part, partIndex) => {
        const partKey = key + '-part-' + partIndex;
        const [detail, body] = item(partitionSection, [part.id, part.mount || part.fs].filter(Boolean).join(' · '), () => {
          disk.partitions = partitions.filter((_, i) => i !== partIndex);
          redraw(key);
        });
        detail.dataset.key = partKey;
        detail.open = initial.has(partKey);
        const metrics = grid();
        body.append(metrics);
        field(metrics, 'Identifiant de partition', part.id, value => { part.id = value.trim(); save(); });
        partitionFields(metrics, part, partTypes);
      });
    });

    for (const [key, title, label] of arrayFields) {
      const rows = entries(plan[key]);
      const container = section(storage, title, () => {
        const defaults = key === 'raid_arrays'
          ? {name: freeId(rows.map(row => row.name), 'md'), level: 1, members: [], is_pv: true}
          : key === 'vgs' ? {name: freeId(rows.map(row => row.name), 'vg'), pvs: []}
          : {name: freeId(rows.map(row => row.name), 'lv'), vg: entries(plan.vgs)[0]?.name ?? '', fs: 'ext4', mount: '', size_mb: 0};
        plan[key] = [...rows, defaults];
        redraw(key + '-' + rows.length);
      }, label);
      rows.forEach((row, index) => {
        const rowKey = key + '-' + index;
        const [detail, body, heading] = item(container, row.name || title, () => {
          plan[key] = rows.filter((_, i) => i !== index);
          redraw();
        });
        detail.dataset.key = rowKey;
        detail.open = initial.has(rowKey);
        const fields = grid();
        body.append(fields);
        if (key !== 'logical_volumes') gauge(body, key);
        const set = (name, value) => { row[name] = value; save(); };
        field(fields, 'Nom', row.name, value => { heading.textContent = value || title; set('name', value.trim()); });
        if (key === 'raid_arrays') {
          field(fields, 'Niveau RAID', row.level, value => set('level', Number(value)), 'text',
            [0, 1, 5, 6, 10].map(level => [level, 'RAID ' + level]));
          field(fields, 'Membres (identifiants de partition)', row.members, value => set('members', words(value)));
          field(fields, 'Partitions de remplacement', row.spares, value => set('spares', words(value)));
          field(fields, 'Utiliser comme volume physique LVM', row.is_pv, value => set('is_pv', value), 'checkbox');
        } else if (key === 'vgs') {
          field(fields, 'Volumes physiques (partitions ou grappes)', row.pvs, value => set('pvs', words(value)));
        } else {
          const groups = entries(plan.vgs).map(group => [group.name, group.name]);
          field(fields, 'Groupe de volumes', row.vg, value => set('vg', value), 'text', [['', 'Choisir un groupe'], ...groups]);
          partitionFields(fields, row, filesystems);
        }
      });
    }
    refresh();
  }

  function interfacesEditor(focus) {
    networkEditor.replaceChildren();
    let plan;
    try {
      plan = read('network_plan', {});
    } catch {
      networkEditor.append(node('p', 'Corrigez le format dans les données JSON pour ouvrir l’éditeur.'));
      return;
    }
    const interfaces = entries(plan.interfaces);
    let primary = Number(plan.primary) || 0;
    const save = () => {
      plan.primary = primary;
      plan.interfaces = interfaces;
      raw('network_plan').value = interfaces.length ? JSON.stringify(plan, null, 2) : '';
    };
    const add = () => {
      interfaces.push({match_by: interfaces.length ? 'mac' : 'primary', mode: 'dhcp', index: interfaces.length});
      save();
      interfacesEditor(interfaces.length - 1);
    };
    const container = section(networkEditor, 'Interfaces réseau', add, 'Ajouter une interface');
    if (!interfaces.length) container.append(node('p', 'Sans interface personnalisée, l’installateur utilise la connexion PXE et les réglages du modèle.'));
    if (interfaces.length > 1) {
      field(container, 'Interface principale', primary, value => { primary = Number(value); save(); }, 'text',
        interfaces.map((nic, index) => [index, nic.match?.mac || 'Interface ' + (index + 1)]));
    }
    interfaces.forEach((nic, index) => {
      const [detail, body] = item(container, nic.match?.mac || 'Interface ' + (index + 1), () => {
        interfaces.splice(index, 1);
        interfaces.forEach((row, i) => { row.index = i; });
        primary = index === primary ? 0 : index < primary ? primary - 1 : primary;
        save();
        interfacesEditor();
      });
      detail.open = focus === index || interfaces.length === 1;
      if (focus === index) detail.querySelector('summary').focus();
      const fields = grid();
      body.append(fields);
      const assign = (key, value) => { nic[key] = value; save(); };
      field(fields, 'Identification', nic.match_by ?? 'primary', value => assign('match_by', value), 'text',
        [['primary', 'Carte de démarrage PXE'], ['mac', 'Adresse MAC'], ['index', 'Index d’inventaire']]);
      const mac = field(fields, 'Adresse MAC', nic.match?.mac, value => {
        nic.match = {...nic.match, mac: value.trim().toLowerCase()};
        save();
      });
      mac.setAttribute('list', 'debian-inventory-nics');
      field(fields, 'Index d’inventaire', nic.index ?? index, value => assign('index', value), 'number');
      const modeInput = field(fields, 'Configuration IPv4', nic.mode ?? 'dhcp', value => {
        assign('mode', value);
        staticFields.hidden = value !== 'static';
      }, 'text', [['dhcp', 'DHCP'], ['static', 'IPv4 statique'], ['disabled', 'Désactivée']]);
      const staticFields = grid();
      staticFields.hidden = modeInput.value !== 'static';
      body.append(staticFields);
      const net = (key, value) => { nic.static = {...nic.static, [key]: value}; save(); };
      field(staticFields, 'Adresse IPv4', nic.static?.ip, value => net('ip', value.trim()));
      field(staticFields, 'Préfixe IPv4', nic.static?.cidr, value => net('cidr', value), 'number');
      field(staticFields, 'Passerelle IPv4', nic.static?.gateway, value => net('gateway', value.trim()));
      field(staticFields, 'Serveurs DNS IPv4', nic.static?.dns, value => net('dns', words(value)));
      field(fields, 'VLAN (facultatif)', nic.vlan?.id, value => assign('vlan', value == null ? null : {...nic.vlan, id: value}), 'number');
      const bond = (key, value) => { nic.bond = {...nic.bond, [key]: value}; save(); };
      const advanced = node('details');
      const bondFields = grid();
      advanced.append(node('summary', 'Agrégation réseau'), bondFields);
      body.append(advanced);
      field(bondFields, 'Nom de l’agrégat', nic.bond?.name, value => bond('name', value.trim()));
      field(bondFields, 'Rôle dans l’agrégat', nic.bond?.role ?? '', value => {
        if (!value) assign('bond', null);
        else bond('role', value);
      }, 'text', [['', 'Aucun'], ['master', 'Maître'], ['slave', 'Membre']]);
      field(bondFields, 'Mode d’agrégation', nic.bond?.mode ?? 'active-backup', value => bond('mode', value), 'text',
        ['active-backup', '802.3ad', 'balance-rr', 'balance-xor', 'broadcast', 'balance-tlb', 'balance-alb'].map(value => [value, value]));
    });
  }

  mode?.addEventListener('change', () => storageEditor());
  for (const name of ['partition_recipe', 'wipe_plan', 'disk_constraints']) {
    raw(name)?.addEventListener('change', () => storageEditor());
  }
  raw('network_plan')?.addEventListener('change', () => interfacesEditor());
  // Partir d’un modèle, sur la fiche : sa recette et son effacement remplacent la saisie.
  if (onDevice) {
    const model = raw('preset');
    model.addEventListener('change', () => {
      const choice = model.selectedOptions[0];
      const recipe = raw('partition_recipe');
      if (recipe.value.trim() && !confirm('Remplacer le partitionnement et les effacements saisis par ceux de ce choix ?')) return;
      recipe.value = choice.dataset.plan ?? '';
      const wipes = JSON.parse(choice.dataset.wipes ?? '{}');
      for (const select of form.querySelectorAll('[data-wipe]')) {
        const path = select.dataset.wipe;
        const wanted = wipes[path] ?? wipes[path.slice('/dev/'.length)] ?? wipes['*'];
        select.value = [...select.options].find(option => option.value.startsWith(wanted + ':'))?.value ?? '';
      }
      storageEditor();
    });
  }
  storageEditor();
  if (networkEditor) interfacesEditor();
}
