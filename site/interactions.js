const lightbox = document.querySelector('#lightbox');

if (typeof lightbox.showModal === 'function') {
  const preview = document.querySelector('#lightbox-image');
  let opener;
  for (const link of document.querySelectorAll('[data-shot]')) {
    link.setAttribute('aria-haspopup', 'dialog');
    link.addEventListener('click', (event) => {
      if (event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
      event.preventDefault();
      opener = link;
      preview.src = link.href;
      preview.alt = link.querySelector('img').alt;
      document.querySelector('#lightbox-title').textContent = link.dataset.shot;
      lightbox.showModal();
    });
  }
  lightbox.addEventListener('click', (event) => {
    if (event.target === lightbox) lightbox.close();
  });
  lightbox.addEventListener('close', () => opener?.focus());
}

const copy = document.querySelector('#copy-checksum');
if (navigator.clipboard?.writeText) {
  copy.hidden = false;
  copy.addEventListener('click', async () => {
    const checksum = document.querySelector('#sha256');
    const status = document.querySelector('#copy-status');
    try {
      await navigator.clipboard.writeText(checksum.textContent.trim());
      status.textContent = 'Prüfsumme kopiert.';
    } catch {
      status.textContent = 'Prüfsumme markieren und manuell kopieren.';
    }
  });
}
