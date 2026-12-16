const video = document.querySelector('.player video');
const play = document.querySelector('.player button');
video.controls = false;
play.hidden = false;
function playFilm(start) {
  play.hidden = true;
  video.controls = true;
  video.currentTime = start;
  video.focus({ preventScroll: true });
  video.play().catch(() => {
    const download = video.querySelector('a');
    if (video.error && download) video.after(download);
  });
}

play.addEventListener('click', () => playFilm(0));
for (const chapter of document.querySelectorAll('.chapters a')) {
  chapter.addEventListener('click', event => {
    if (event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
    event.preventDefault();
    playFilm(Number(chapter.hash.slice(3)));
    video.scrollIntoView({ block: 'center' });
  });
}

const controls = document.querySelector('.switch');
const views = controls.querySelectorAll('button');

function showView(selected) {
  for (const button of views) {
    button.setAttribute('aria-pressed', String(button === selected));
    document.getElementById(button.getAttribute('aria-controls')).hidden = button !== selected;
  }
}

for (const button of views) {
  button.addEventListener('click', () => showView(button));
}
showView(views[0]);
controls.hidden = false;

for (const button of document.querySelectorAll('.command button')) {
  if (!navigator.clipboard) break;
  button.hidden = false;
  button.setAttribute('aria-live', 'polite');
  let reset;
  button.addEventListener('click', async () => {
    const code = button.previousElementSibling;
    try {
      await navigator.clipboard.writeText(code.textContent);
      button.textContent = 'Copied!';
    } catch {
      window.getSelection().selectAllChildren(code);
      button.textContent = 'Selected';
    }
    clearTimeout(reset);
    reset = setTimeout(() => { button.textContent = 'Copy'; }, 2500);
  });
}
