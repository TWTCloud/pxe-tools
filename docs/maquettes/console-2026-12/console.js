// SPDX-License-Identifier: LGPL-3.0-only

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
  const installed = query.get("phase") === "termine" ? deviceKey : query.get("installation");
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
    if (installed) url.searchParams.set("installation", installed);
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
      row.querySelector("[data-add-name]").textContent = added.name;
      row.querySelector("[data-add-mac]").textContent = added.mac;
      if (discovered) {
        const status = row.querySelector("[data-add-state]");
        status.classList.remove("badge--wait");
        status.textContent = "Détecté";
        row.querySelector("[data-add-ip]").textContent = "192.0.2.40";
        row.querySelector("[data-add-last]").textContent = "À l’instant";
      }
      fleet.prepend(row);
      if (installed === "ajoute") installedRow = row;
    }

    const rows = [...fleet.rows];
    showText("[data-device-count]", rows.length);
    if (installedRow) {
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
      showText("[data-device-notes]", "Aucune note pour cet appareil.");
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

    const rediscover = document.querySelector("[data-rediscover]");
    rediscover?.addEventListener("click", () => {
      document.querySelector("[data-rediscover-result]").hidden = false;
    });

    const tablist = document.querySelector("[data-tabs]");
    if (!tablist) return;
    const tabs = [...tablist.querySelectorAll("[role=tab]")];

    function selectTab() {
      const selected = tabs.find(tab => tab.hash === window.location.hash) || tabs[0];
      for (const tab of tabs) {
        const active = tab === selected;
        tab.setAttribute("aria-selected", String(active));
        tab.tabIndex = active ? 0 : -1;
        const panel = document.getElementById(tab.getAttribute("aria-controls"));
        panel.hidden = !active;
        panel.tabIndex = 0;
      }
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
    selectTab();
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
      proxy: "En mode Proxy DHCP, un serveur existant attribue les adresses IP. PXE Tools indique seulement comment démarrer.",
      serveur: "PXE Tools attribue les adresses IP et indique aux appareils comment démarrer.",
      desactive: "PXE Tools ne répondra pas aux demandes de démarrage réseau.",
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
  });
})();
