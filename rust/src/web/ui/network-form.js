// SPDX-License-Identifier: LGPL-3.0-only

document.addEventListener('DOMContentLoaded', () => {
  for (const form of document.querySelectorAll('[data-network-form]')) {
    const addresses = Array.from(form.querySelectorAll('input[name^="network_address_"]'));
    const server = form.querySelector('[data-dhcp-server]');
    const advanced = form.querySelector('[data-network-advanced]');

    function updateNetwork() {
      const role = form.elements.role.value;
      const servesAddresses = role === 'server';
      if (servesAddresses && addresses.filter(input => input.checked).length > 1) {
        for (const input of addresses) input.checked = false;
      }
      addresses.forEach((input, index) => {
        input.type = servesAddresses ? 'radio' : 'checkbox';
        input.name = servesAddresses ? 'network_address' : `network_address_${index}`;
        input.disabled = role === 'console';
      });
      server.disabled = !servesAddresses;
      for (const input of server.querySelectorAll('[data-dhcp-required]')) {
        input.required = servesAddresses;
      }
      if (!advanced) return;

      advanced.hidden = servesAddresses || role === 'console';
      const isSingle = addresses.filter(input => input.checked).length === 1;
      const clientScope = advanced.querySelector('[data-network-scope]');
      const customEnabled = form.elements.custom_client_subnet.checked;
      clientScope.hidden = !isSingle;
      clientScope.disabled = !isSingle || advanced.hidden;
      advanced.querySelector('[data-network-scope-note]').hidden = isSingle;
      advanced.querySelector('[data-custom-client-subnet]').hidden = !customEnabled;
      form.elements.pxe_subnet.disabled = !customEnabled;
      const proxyScope = advanced.querySelector('[data-proxy-scope]');
      proxyScope.hidden = !isSingle || role !== 'proxy';
      proxyScope.disabled = proxyScope.hidden;
    }

    form.addEventListener('change', updateNetwork);
    updateNetwork();
  }
}, { once: true });
