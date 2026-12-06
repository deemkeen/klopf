// Applies the colors chosen in the top bar before the page is drawn, so it does not flash.
// Auto, the default, leaves it to the computer's setting.
(() => {
  try {
    const t = localStorage.getItem('klopf-theme');
    if (t === 'light' || t === 'dark') document.documentElement.dataset.theme = t;
  } catch {}
})();
