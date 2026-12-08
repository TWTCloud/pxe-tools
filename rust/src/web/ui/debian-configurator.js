// SPDX-License-Identifier: LGPL-3.0-only

for (const editor of document.querySelectorAll('[data-debian-configurator]:not([data-correction])')) {
  const form = editor.closest('form');
  const raw = name => form.elements.namedItem(name);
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
  const storage = editor.querySelector('[data-debian-storage]');
  const networkEditor = editor.querySelector('[data-debian-network]');
  const mode = raw('partition_mode');

  function read(name, defaultValue) {
    const value = raw(name).value.trim();
    if (!value || value === '[]' || value === 'null') return defaultValue;
    const parsed = JSON.parse(value);
    if (!object(parsed)) throw new Error('Le plan doit être un objet JSON.');
    return parsed;
  }

  function storageEditor(initial = new Set()) {
    storage.replaceChildren();
    storage.hidden = mode.value !== 'custom';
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
    const save = () => {
      plan.disks = disks;
      plan.target_disks = disks.map(disk => disk.path);
      raw('partition_recipe').value = JSON.stringify(plan, null, 2);
    };
    const redraw = (focus) => {
      const open = new Set([...storage.querySelectorAll('details[open]')].map(row => row.dataset.key));
      if (focus) open.add(focus);
      save();
      storageEditor(open);
      if (focus) [...storage.querySelectorAll('details')].find(row => row.dataset.key === focus)?.querySelector('summary').focus();
    };
    const saveWipes = () => { raw('wipe_plan').value = JSON.stringify(wipes, null, 2); };
    const saveConstraints = () => { raw('disk_constraints').value = JSON.stringify(constraints, null, 2); };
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
    if (!disks.length) diskSection.append(node('p', 'Ajoutez les disques à partitionner pour ce modèle.'));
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
      const pathInput = field(fields, 'Chemin du disque', disk.path, value => {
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
      });
      pathInput.setAttribute('list', 'debian-inventory-disks');
      pathInput.placeholder = '/dev/sda';
      field(fields, 'Effacement avant installation', wipes[oldPath] ?? wipes['*'] ?? 'aucun',
        value => { if ((disk.path ?? '').startsWith('/dev/')) { wipes[disk.path] = value; saveWipes(); } },
        'text', [['aucun', 'Aucun'], ['partial', 'Partiel'], ['full', 'Complet']]);
      if (disks.length === 1 && !entries(plan.raid_arrays).length) {
        field(fields, 'Numéro de série requis (facultatif)', constraints[oldPath]?.serial ?? constraints[oldPath],
          value => {
            if (!(disk.path ?? '').startsWith('/dev/')) return;
            if (value.trim()) constraints[disk.path] = value.trim();
            else delete constraints[disk.path];
            saveConstraints();
          });
      }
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

  mode.addEventListener('change', () => storageEditor());
  for (const name of ['partition_recipe', 'wipe_plan', 'disk_constraints']) {
    raw(name).addEventListener('change', () => storageEditor());
  }
  raw('network_plan').addEventListener('change', () => interfacesEditor());
  storageEditor();
  interfacesEditor();
}
