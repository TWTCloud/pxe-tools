// SPDX-License-Identifier: LGPL-3.0-only

document.addEventListener('DOMContentLoaded', () => {
  for (const form of document.querySelectorAll('[data-network-form]')) {
    const scope = form.querySelector('[data-proxy-scope]');
    const subnet = scope.querySelector('input');
    const notice = form.querySelector('[data-proxy-multiple]');
    const server = form.querySelector('[data-dhcp-server]');

    function updateProxyScope() {
      const proxy = form.querySelector('input[name="role"][value="proxy"]').checked;
      const multiple = form.querySelectorAll('input[name^="network_address_"]:checked').length > 1;
      const available = proxy && !multiple;
      scope.hidden = !available;
      subnet.disabled = !available;
      notice.hidden = !proxy || !multiple;
      const servesAddresses = form.querySelector('input[name="role"][value="server"]').checked;
      server.disabled = !servesAddresses;
      for (const input of server.querySelectorAll('[data-dhcp-required]')) {
        input.required = servesAddresses;
      }
    }

    form.addEventListener('change', updateProxyScope);
    updateProxyScope();
  }
}, { once: true });
