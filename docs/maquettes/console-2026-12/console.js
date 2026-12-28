// SPDX-License-Identifier: AGPL-3.0-only

(() => {
  const page = new URL(window.location.href);
  const query = page.searchParams;
  const preferred = matchMedia("(prefers-color-scheme: dark)");
  const root = document.documentElement;
  const requestedTheme = query.get("theme");

  if (requestedTheme === "light" || requestedTheme === "dark") {
    root.dataset.theme = requestedTheme;
  }

  const demoMac = /^02:00:00:00:00:[0-9a-f]{2}$/i;
  const hostPattern = /^[a-z0-9][a-z0-9-]{0,62}$/;
  const mac = query.get("mac") || "";
  const discovered = query.get("inventaire") === "recu";
  const added = demoMac.test(mac)
    ? { name: query.get("machine")?.trim().slice(0, 63) || "Appareil sans nom", mac }
    : null;
  const usingAdded = added !== null && query.get("appareil") === "ajoute";
  const device = usingAdded ? added : { name: "atelier-01", mac: "02:00:00:00:00:01" };
  const deviceKey = usingAdded ? "ajoute" : "atelier-01";
  const installation = query.get("phase") === "annule" ? null : query.get("installation");
  const installed = query.get("phase") === "termine" ? deviceKey : installation;
  const serialSuffix = Number.parseInt(device.mac.slice(-2), 16).toString().padStart(2, "0");
  const host = query.get("hote") || "";
  const disks = {
    nvme: { label: "Atlas NVMe 512 · 476,9 Gio", path: "/dev/nvme0n1", serial: "AUDIT-NVME-" + serialSuffix },
    sata: { label: "Archive SATA 4 To · 3,6 Tio", path: "/dev/sda", serial: "AUDIT-SATA-" + serialSuffix },
    mmc: { label: "Mémoire eMMC · 59,6 Gio", path: "/dev/mmcblk0", serial: "AUDIT-MMC-" + serialSuffix },
  };
  const requestedDisk = query.get("disque");
  const diskId = Object.hasOwn(disks, requestedDisk) ? requestedDisk : "nvme";

  function linkTo(path, { current = false, progress = false } = {}) {
    const url = new URL(path, page);
    if (root.dataset.theme) url.searchParams.set("theme", root.dataset.theme);
    if (installed && !url.searchParams.has("installation")) url.searchParams.set("installation", installed);
    if (url.searchParams.get("phase") === "annule") url.searchParams.delete("installation");
    if (page.pathname.endsWith("/suivi.html") && query.get("phase") === "attente" && url.pathname.endsWith("/appareil.html")) {
      url.searchParams.set("installation", "programmee");
    }
    if (added) {
      url.searchParams.set("machine", added.name);
      url.searchParams.set("mac", added.mac);
      if (discovered) url.searchParams.set("inventaire", "recu");
      if (current && usingAdded) url.searchParams.set("appareil", "ajoute");
    }
    if (progress) {
      if (hostPattern.test(host)) url.searchParams.set("hote", host);
      url.searchParams.set("disque", diskId);
    }
    return url;
  }

  function showText(selector, text) {
    for (const element of document.querySelectorAll(selector)) element.textContent = text;
  }

  function formValue(form, field) {
    return new FormData(form).get(field);
  }

  function showLocalTimes() {
    const times = document.querySelectorAll("time[data-local-time]");
    if (!times.length) return;
    let formatter;
    try {
      formatter = new Intl.DateTimeFormat("fr-FR", {
        year: "numeric",
        month: "short",
        day: "numeric",
        hour: "2-digit",
        minute: "2-digit",
        second: "2-digit",
        timeZoneName: "shortOffset",
      });
    } catch {
      // The HTML includes the date and time in UTC.
      return;
    }
    for (const time of times) {
      const instant = new Date(time.dateTime);
      if (Number.isFinite(instant.getTime())) time.textContent = formatter.format(instant);
    }
  }

  function setupTheme() {
    const toggle = document.querySelector("[data-theme-toggle]");
    const links = [...document.querySelectorAll("a[href]")].map(link => [link, link.getAttribute("href")]);

    function update() {
      const currentTheme = root.dataset.theme || (preferred.matches ? "dark" : "light");
      toggle.textContent = currentTheme === "dark" ? "Thème clair" : "Thème sombre";
      for (const [link, path] of links) {
        if (!new URL(path, page).pathname.endsWith(".html") || path.startsWith("#")) continue;
        link.href = linkTo(path, {
          current: link.hasAttribute("data-current-device"),
          progress: link.hasAttribute("data-progress-link"),
        });
      }
    }

    toggle.hidden = false;
    toggle.addEventListener("click", () => {
      const currentTheme = root.dataset.theme || (preferred.matches ? "dark" : "light");
      root.dataset.theme = currentTheme === "dark" ? "light" : "dark";
      update();
    });
    preferred.addEventListener("change", update);
    update();
  }

  function setupInventory() {
    const fleet = document.querySelector("[data-fleet]");
    if (!fleet) return;

    let installedRow = installed === "atelier-01" ? fleet.querySelector("[data-demo]") : null;
    if (added) {
      const row = document.querySelector("#appareil-ajoute").content.firstElementChild.cloneNode(true);
      row.dataset.addedRow = "";
      row.querySelector("[data-add-name]").textContent = added.name;
      row.querySelector("[data-add-mac]").textContent = added.mac;
      if (discovered) {
        const status = row.querySelector("[data-add-state]");
        status.classList.remove("badge--wait");
        status.textContent = "Détecté";
        row.querySelector("[data-add-ip]").textContent = "192.0.2.40";
        row.querySelector("[data-add-last]").hidden = false;
        row.querySelector("[data-add-no-contact]").hidden = true;
      }
      fleet.prepend(row);
      if (installed === "ajoute") installedRow = row;
    }

    const deleted = query.get("suppression");
    const deletedRow = deleted === "atelier-01" ? fleet.querySelector("[data-demo]:not([data-added-row])")
      : deleted === "ajoute" ? fleet.querySelector("[data-added-row]") : null;
    if (deletedRow) {
      deletedRow.remove();
      document.querySelector("[data-deleted-feedback]").hidden = false;
    }
    const rows = [...fleet.rows];
    showText("[data-device-count]", rows.length);
    if (installedRow?.isConnected) {
      installedRow.dataset.group = "installe";
      const badge = installedRow.querySelector(".badge");
      badge.className = "badge badge--good";
      badge.textContent = "Installé";
      showText("[data-installed-count]", "3");
    }
    const search = document.querySelector("[data-filter-search]");
    const filter = document.querySelector("[data-filter-state]");
    const empty = document.querySelector("[data-filter-empty]");
    const result = document.querySelector("[data-filter-result]");

    function normalize(text) {
      return text.toLowerCase().normalize("NFD").replace(/\p{M}/gu, "");
    }

    function update() {
      const term = normalize(search.value.trim());
      let visible = 0;
      for (const row of rows) {
        const matchesText = normalize(row.textContent).includes(term);
        const matchesState = !filter.value || row.dataset.group === filter.value;
        row.hidden = !(matchesText && matchesState);
        if (!row.hidden) visible += 1;
      }
      empty.hidden = visible !== 0;
      result.textContent = visible === 1 ? "1 appareil affiché" : visible + " appareils affichés";
    }

    search.addEventListener("input", update);
    filter.addEventListener("change", update);
  }

  function setupAdd() {
    const form = document.querySelector("[data-add-form]");
    if (!form) return;

    const field = form.elements.mac;
    const conflict = document.querySelector("#mac-conflit");
    field.addEventListener("input", () => {
      conflict.hidden = true;
      field.removeAttribute("aria-invalid");
    });
    form.addEventListener("submit", event => {
      event.preventDefault();
      const enteredMac = field.value.toLowerCase();
      const suffix = Number.parseInt(enteredMac.slice(-2), 16);

      if ((suffix >= 1 && suffix <= 13) || enteredMac === added?.mac) {
        conflict.hidden = false;
        field.setAttribute("aria-invalid", "true");
        field.focus();
        return;
      }

      const url = linkTo("appareil.html?appareil=ajoute");
      url.searchParams.set("mac", enteredMac);
      url.searchParams.set("machine", form.elements.machine.value.trim());
      url.searchParams.delete("inventaire");
      if (installed === "ajoute") url.searchParams.delete("installation");
      window.location.assign(url);
    });
  }

  function setupDevice() {
    showText("[data-current-name]", device.name);
    showText("[data-current-mac]", device.mac);
    for (const [disk, { serial }] of Object.entries(disks)) {
      showText("[data-current-serial=" + disk + "]", serial);
    }
    showText("[data-current-serial=system]", "AUDIT-SYSTEM-" + serialSuffix);
    const badge = document.querySelector("[data-current-state]");
    if (usingAdded) {
      showText("[data-current-ip]", discovered ? "192.0.2.40" : "IP inconnue");
      showText("[data-device-notes]", "");
      const initialObservation = document.querySelector("[data-reference-observation]");
      if (initialObservation && discovered) {
        initialObservation.hidden = true;
        document.querySelector("[data-added-observation]").hidden = false;
      }
    }
    if (usingAdded && !discovered) {
      for (const ready of document.querySelectorAll("[data-ready]")) ready.hidden = true;
      for (const pending of document.querySelectorAll("[data-pending]")) pending.hidden = false;
      if (badge) {
        badge.classList.add("badge--wait");
        badge.textContent = "Inventaire attendu";
      }
    } else if (installed === deviceKey && badge) {
      badge.classList.add("badge--good");
      badge.textContent = "Installé";
      showText("[data-device-install-state]", "Debian installé");
      showText("[data-device-image-label]", "Image installée");
    }

    const tablist = document.querySelector("[data-tabs]");
    if (!tablist) return;
    if (query.get("ansible") === "desactive") {
      document.querySelector("#onglet-ansible").remove();
      document.querySelector("#ansible").remove();
    }
    const tabs = [...tablist.querySelectorAll("[role=tab]")];

    function selectTab() {
      const target = document.getElementById(window.location.hash.slice(1));
      const activePanel = target?.closest("[role=tabpanel]");
      const selected = tabs.find(tab => tab.getAttribute("aria-controls") === activePanel?.id) || tabs[0];
      for (const tab of tabs) {
        const active = tab === selected;
        tab.setAttribute("aria-selected", String(active));
        tab.tabIndex = active ? 0 : -1;
        const panel = document.getElementById(tab.getAttribute("aria-controls"));
        panel.hidden = !active;
        panel.tabIndex = 0;
      }
      if (target instanceof HTMLDetailsElement) target.open = true;
    }

    for (const tab of tabs) {
      tab.addEventListener("click", event => {
        event.preventDefault();
        if (window.location.hash !== tab.hash) window.history.pushState(null, "", tab.hash);
        selectTab();
      });
    }

    tablist.addEventListener("keydown", event => {
      const keys = ["ArrowLeft", "ArrowRight", "Home", "End"];
      if (!keys.includes(event.key)) return;
      const index = tabs.indexOf(event.target);
      const positions = [(index + tabs.length - 1) % tabs.length, (index + 1) % tabs.length, 0, tabs.length - 1];
      const next = tabs[positions[keys.indexOf(event.key)]];
      event.preventDefault();
      next.focus();
      next.click();
    });
    window.addEventListener("hashchange", selectTab);
    window.addEventListener("popstate", selectTab);
    selectTab();
    const openingTab = document.getElementById(window.location.hash.slice(1));
    if (openingTab?.getAttribute("role") === "tabpanel") {
      window.addEventListener("load", () => requestAnimationFrame(() => {
        if (document.activeElement === openingTab) openingTab.blur();
        window.scrollTo(0, 0);
      }), { once: true });
    }
    setupDevicePanels();
  }

  const storageKey = "pxe-tools-maquette:" + device.mac;

  function readDeviceState() {
    try {
      return JSON.parse(sessionStorage.getItem(storageKey)) || {};
    } catch {
      return {};
    }
  }

  function rememberDeviceState(state) {
    try {
      sessionStorage.setItem(storageKey, JSON.stringify(state));
    } catch {
      // The current page also works when the browser restricts storage for local files.
    }
  }

  function addDeviceEvents(container, messages) {
    for (const message of [...messages].reverse()) {
      const item = document.createElement("li");
      const description = document.createElement("span");
      description.textContent = message;
      const label = document.createElement("span");
      label.className = "help";
      label.textContent = "Simulation";
      item.append(description, label);
      container.prepend(item);
    }
  }

  function setupDevicePanels() {
    const saved = readDeviceState();
    const forms = Object.fromEntries([...document.querySelectorAll("[data-device-form]")]
      .map(form => [form.dataset.deviceForm, form]));
    const next = document.querySelector("[data-next-instruction]");
    const badge = document.querySelector("[data-current-state]");
    const events = document.querySelector("[data-device-events]");
    const boot = forms.boot.elements;
    const corrections = forms.status.elements.statut;
    let diagnostic = query.get("diagnostic") === "actif";
    let planned = installation === "programmee";
    let rescue = query.get("recuperation") === "active" || saved.rescue === true;
    let power = query.get("instruction") === "arret" ? "Arrêt demandé" : saved.power || "";
    let reservation = query.get("reservation") === "active";
    const initialState = badge.textContent;

    function show(selector, visible) {
      document.querySelector(selector).hidden = !visible;
    }

    function announce(element, message) {
      element.textContent = message;
      element.hidden = false;
    }

    function record(message) {
      saved.events = [message, ...(saved.events || [])].slice(0, 8);
      addDeviceEvents(events, [message]);
      rememberDeviceState(saved);
    }

    if (saved.events) addDeviceEvents(events, saved.events);
    if (typeof saved.notes === "string") forms.notes.elements.notes.value = saved.notes;
    if (saved.protocol) boot.protocole.value = saved.protocol;
    if (installed === deviceKey && !saved.local) {
      boot.demarrageLocal.add(new Option("Activé après installation PXE", "pxe", true, true));
    }
    if (saved.local) boot.demarrageLocal.value = saved.local;
    const automaticDeployment = forms["ansible-auto"]?.elements.automatique;
    if (automaticDeployment) automaticDeployment.checked = saved.auto === true;
    corrections.value = saved.status || (installed === deviceKey ? "installed" : "discovered");
    const json = { boot_mac: device.mac, discovery_ip: usingAdded ? "192.0.2.40" : "192.0.2.21", cpu_cores: 8, memory_kb: 33554432 };
    showText("[data-inventory-json]", JSON.stringify(json, null, 2));
    showText("[data-current-serial=usb]", "AUDIT-USB-" + serialSuffix);
    if (usingAdded && !discovered) return;

    function render() {
      next.textContent = power || (rescue ? "Récupération au démarrage réseau" : diagnostic ? "Diagnostic au prochain démarrage réseau"
        : planned ? "Installation au prochain démarrage réseau" : "Aucune instruction programmée");
      show("[data-installation-scheduled]", planned);
      show("[data-last-installation]", installed === deviceKey);
      show("[data-power-scheduled]", ["Arrêt demandé", "Redémarrage demandé"].includes(power));
      show("[data-diagnostic-start]", !diagnostic);
      show("[data-device-action=cancel-diagnostic]", diagnostic);
      show("[data-device-command=rescue-enter]", !rescue);
      show("[data-device-command=rediscover]", !rescue);
      show("[data-device-command=rescue-exit]", rescue);
      show("[data-reservation-active]", reservation);
      show("[data-reservation-empty]", !reservation);
      const savedStatus = [...corrections.options].find(option => option.value === saved.status);
      badge.textContent = rescue ? "Mode récupération" : diagnostic ? "Diagnostic programmé"
        : savedStatus?.textContent || initialState;
      badge.className = "badge";
      if (rescue || diagnostic) badge.classList.add("badge--wait");
      else if (["Installé", "Provisionné", "Diagnostic terminé"].includes(badge.textContent)) badge.classList.add("badge--good");
      else if (badge.textContent === "Échec") badge.classList.add("badge--error");
    }

    const actions = {
      "cancel-power": () => {
        power = "";
        saved.power = "";
        return "Instruction annulée";
      },
      "cancel-diagnostic": () => {
        diagnostic = false;
        return "Diagnostic annulé";
      },
      "cancel-install": () => {
        planned = false;
        return "Installation programmée annulée";
      },
      "remove-reservation": () => {
        reservation = false;
        return "Réservation DHCP retirée";
      },
      "ansible-pull": () => "Synchronisation du dépôt Ansible demandée",
      "ansible-redeploy": () => "Redéploiement du rôle Ansible demandé",
      "ansible-retry": () => "Nouvelle exécution Ansible demandée",
    };
    for (const button of document.querySelectorAll("[data-device-action]")) {
      button.addEventListener("click", () => {
        const action = button.dataset.deviceAction;
        const message = actions[action]();
        const selector = {
          "cancel-diagnostic": "[data-diagnostic-feedback]",
          "remove-reservation": "[data-reservation-feedback]",
          "cancel-power": "[data-followup-feedback]",
          "cancel-install": "[data-followup-feedback]",
        }[action] || "[data-ansible-feedback]";
        if (action === "ansible-redeploy" || action === "ansible-retry") {
          showText("[data-ansible-last]", "Exécution demandée");
        }
        const feedback = document.querySelector(selector);
        announce(feedback, message + " · simulation");
        record(message);
        render();
        if (button.hidden || button.closest("[hidden]")) {
          feedback.tabIndex = -1;
          feedback.focus();
        }
      });
    }

    const effects = {
      restart: ["Redémarrer l’appareil", "redémarrera dès le traitement de la commande. Les services et les sessions ouvertes seront interrompus.", "Redémarrage demandé"],
      shutdown: ["Arrêter l’appareil", "sera éteint. Rallumez-le pour remettre les services en route.", "Arrêt demandé"],
      rediscover: ["Redémarrer pour refaire l’inventaire", "redémarrera sur l’environnement PXE pour relever de nouveau son matériel. Les services seront interrompus.", "Nouvel inventaire demandé"],
      "rescue-enter": ["Redémarrer en mode récupération", "redémarrera en récupération et reviendra dans ce mode à chaque démarrage jusqu’à sa désactivation. Les services seront interrompus.", "Mode récupération activé"],
      "rescue-exit": ["Quitter le mode récupération", "retrouvera son environnement de démarrage habituel au prochain démarrage.", "Mode récupération désactivé"],
    };
    const dialog = document.querySelector("#confirmation-commande");
    let currentCommand;
    for (const trigger of document.querySelectorAll("[data-device-command]")) {
      trigger.addEventListener("click", () => {
        currentCommand = trigger.dataset.deviceCommand;
        const [title, effect] = effects[currentCommand];
        showText("[data-command-title]", title);
        showText("[data-command-effect]", effect);
        showText("[data-command-submit]", title);
        dialog.showModal();
      });
    }
    dialog.querySelector("[data-dismiss-command]").addEventListener("click", () => dialog.close());
    dialog.querySelector("form").addEventListener("submit", event => {
      event.preventDefault();
      const message = effects[currentCommand][2];
      if (currentCommand.startsWith("rescue-")) {
        rescue = currentCommand === "rescue-enter";
        saved.rescue = rescue;
        power = "";
      } else {
        power = message;
      }
      saved.power = power;
      dialog.close();
      const feedback = document.querySelector("[data-command-feedback]");
      announce(feedback, message + " · simulation");
      feedback.tabIndex = -1;
      feedback.focus();
      record(message);
      render();
    });

    const changes = {
      notes: () => {
        saved.notes = forms.notes.elements.notes.value;
        return "Notes enregistrées";
      },
      boot: () => {
        saved.protocol = boot.protocole.value;
        saved.local = boot.demarrageLocal.value === "pxe" ? "" : boot.demarrageLocal.value;
        return "Réglages de démarrage enregistrés";
      },
      status: () => {
        saved.status = corrections.value;
        diagnostic = false;
        planned = false;
        power = "";
        saved.power = "";
        return "Suivi corrigé · " + corrections.selectedOptions[0].textContent;
      },
      "ansible-auto": () => {
        saved.auto = automaticDeployment.checked;
        return saved.auto ? "Redéploiement automatique activé" : "Redéploiement automatique désactivé";
      },
    };
    for (const [name, change] of Object.entries(changes)) {
      const form = forms[name];
      if (!form) continue;
      form.addEventListener("submit", event => {
        event.preventDefault();
        const message = change();
        announce(form.querySelector("[data-feedback]"), message + " · simulation");
        record(message);
        render();
      });
    }
    forms.delete.addEventListener("submit", event => {
      event.preventDefault();
      const url = linkTo("index.html");
      url.searchParams.set("suppression", deviceKey);
      window.location.assign(url);
    });
    if (diagnostic) {
      announce(document.querySelector("[data-diagnostic-feedback]"), "Diagnostic programmé pour le prochain démarrage réseau · simulation");
    }
    if (query.get("diagnostic") === "termine") {
      show("[data-diagnostic-completed]", true);
      show("[data-diagnostic-unrecorded]", false);
    }
    render();
  }

  function setupActivity() {
    const list = document.querySelector("[data-activity-events]");
    if (!list) return;
    addDeviceEvents(list, readDeviceState().events || []);
  }

  function setupDiagnostics() {
    const form = document.querySelector("[data-diagnostic-form]");
    if (!form) return;
    const tests = [...form.querySelectorAll("[data-test-mode]")];
    const warning = form.querySelector("[data-test-warning]");
    const confirmation = form.elements.confirmation;
    const submit = form.querySelector("button[type=submit]");
    const validation = form.querySelector("[data-test-error]");

    function update() {
      const destructive = tests.some(test => test.value.endsWith("_rw"));
      warning.hidden = !destructive;
      confirmation.disabled = !destructive;
      submit.classList.toggle("button--confirm", destructive);
      submit.classList.toggle("button--primary", !destructive);
      submit.textContent = destructive ? "Effacer et tester les disques" : "Programmer les tests";
      validation.hidden = true;
    }

    form.addEventListener("change", event => {
      if (event.target.hasAttribute("data-test-mode")) confirmation.value = "";
      update();
    });
    form.addEventListener("submit", event => {
      event.preventDefault();
      const selected = tests.filter(test => test.value);
      if (!selected.length) {
        validation.hidden = false;
        tests[0].focus();
        return;
      }
      const state = readDeviceState();
      const testNames = selected.map(test => disks[test.dataset.testMode].label + " · " + test.selectedOptions[0].textContent);
      state.events = ["Diagnostic programmé : " + testNames.join(", "), ...(state.events || [])].slice(0, 8);
      rememberDeviceState(state);
      window.location.assign(linkTo("appareil.html?diagnostic=actif#stockage", { current: true }));
    });
    update();
  }

  function setupInstall() {
    const form = document.querySelector("[data-install-form]");
    if (!form) return;

    form.elements.hote.value = hostPattern.test(device.name) ? device.name : "";
    function updateDisk() {
      const disk = disks[formValue(form, "disque")];
      document.querySelector("[data-no-disk]").hidden = Boolean(disk);
      document.querySelector("[data-disk-picked]").hidden = !disk;
      form.elements.confirme.disabled = !disk;
      if (!disk) return;
      showText("[data-selected-disk]", disk.label);
    }

    form.addEventListener("change", event => {
      if (event.target.name !== "disque") return;
      updateDisk();
      form.elements.confirme.checked = false;
    });
    form.addEventListener("submit", event => {
      event.preventDefault();
      const url = linkTo("suivi.html?phase=attente", { current: true });
      url.searchParams.set("hote", form.elements.hote.value);
      url.searchParams.set("disque", formValue(form, "disque"));
      if (installed === deviceKey) url.searchParams.delete("installation");
      window.location.assign(url);
    });
    updateDisk();
  }

  function setupProgress() {
    const steps = document.querySelector("[data-install-steps]");
    if (!steps) return;
    const phases = {
      attente: { label: "En attente", tone: "wait", reached: 1, step: "En attente du démarrage" },
      encours: { label: "En cours", tone: "active", reached: 3, step: "En cours" },
      termine: { label: "Terminé", tone: "good", reached: 5, step: "Terminé" },
      erreur: { label: "Échec", tone: "error", reached: 2, step: "Échec du téléchargement" },
      annule: { label: "Annulé", tone: "neutral", reached: 1, step: "Annulé" },
    };
    const requested = query.get("phase");
    const phase = Object.hasOwn(phases, requested) ? requested : "attente";
    const { label, tone, reached, step } = phases[phase];
    const badge = document.querySelector("[data-install-state]");
    badge.className = "badge badge--" + tone;
    badge.textContent = label;
    showText("[data-hostname]", hostPattern.test(host) ? host : device.name);
    showText("[data-selected-disk]", disks[diskId].label);
    for (const element of document.querySelectorAll("[data-phase]")) {
      element.hidden = element.dataset.phase !== phase;
    }

    [...steps.children].forEach((item, index) => {
      const passed = index < reached;
      const current = index === reached;
      const mark = item.querySelector(".step-number");
      mark.textContent = passed ? "✓" : index + 1;
      item.removeAttribute("aria-current");
      item.dataset.kind = passed ? "done" : "";
      const state = item.querySelector("[data-step-state]");
      state.textContent = passed ? "Terminé" : "À venir";
      if (!passed && phase === "annule") state.textContent = "Non exécuté";
      if (current) {
        if (phase !== "annule") item.setAttribute("aria-current", "step");
        item.dataset.kind = tone;
        state.textContent = step;
      }
    });
  }

  function setupWipe() {
    const form = document.querySelector("[data-wipe-form]");
    if (!form) return;
    const dialog = document.querySelector("[data-wipe-dialog]");
    const confirmation = document.querySelector("[data-wipe-confirm]");
    const result = document.querySelector("[data-wipe-result]");

    form.addEventListener("submit", event => {
      event.preventDefault();
      const disk = disks[formValue(form, "disque")];
      showText("[data-selected-disk]", disk.label);
      showText("[data-wipe-serial]", disk.path + " · " + disk.serial);
      showText("[data-wipe-mode]", form.elements.mode.selectedOptions[0].textContent);
      showText("[data-wipe-after]", form.elements.apres.selectedOptions[0].textContent);
      confirmation.reset();
      dialog.showModal();
    });

    dialog.querySelector("[data-close-dialog]").addEventListener("click", () => dialog.close());
    confirmation.addEventListener("submit", event => {
      event.preventDefault();
      dialog.close();
      result.hidden = false;
      result.focus();
    });
  }

  function setupSettings() {
    const form = document.querySelector("[data-network-form]");
    if (!form) return;
    const result = document.querySelector("[data-network-result]");
    const mode = form.elements.mode;
    const message = {
      proxy: "En mode Proxy DHCP, un serveur existant attribue les adresses IP. TWT Deploy indique seulement comment démarrer.",
      serveur: "TWT Deploy attribue les adresses IP et indique aux appareils comment démarrer.",
      desactive: "TWT Deploy ne répondra pas aux demandes de démarrage réseau.",
    };

    mode.addEventListener("change", () => {
      showText("#info-mode", message[mode.value]);
      for (const field of document.querySelectorAll("[data-network-active]")) {
        field.hidden = mode.value === "desactive";
        field.querySelector("input, select").disabled = field.hidden;
      }
      document.querySelector("[data-network-warning]").hidden = mode.value !== "serveur";
      result.hidden = true;
    });
    form.addEventListener("input", () => { result.hidden = true; });
    form.addEventListener("submit", event => {
      event.preventDefault();
      result.hidden = false;
    });
  }

  document.addEventListener("DOMContentLoaded", () => {
    setupInventory();
    setupTheme();
    setupAdd();
    setupDevice();
    setupInstall();
    setupProgress();
    setupWipe();
    setupSettings();
    setupActivity();
    setupDiagnostics();
    showLocalTimes();
  });
})();
