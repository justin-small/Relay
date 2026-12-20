// Preserve existing Console and Grid links while exposing only these layouts.
const modes = [0, 2];
const stage = document.getElementById('stage');
const picker = document.querySelector('.proto-picker');
const items = [...picker.querySelectorAll('.proto-picker-item:not(.proto-picker-replay)')];
const replay = picker.querySelector('.proto-picker-replay');
let current = 0;


function mount(i) {
  stage.innerHTML = '';
  // Clear first, render next frame, so entrance animations re-run.
  requestAnimationFrame(() => { stage.innerHTML = variants[i](); });
}

function setActive(i) {
  const position = modes.indexOf(i);
  if (position < 0) return;
  current = i;
  items.forEach((el, j) => {
    el.toggleAttribute('data-active', j === position);
    if (j === position) el.setAttribute('aria-current', 'true');
    else el.removeAttribute('aria-current');
  });
  const url = new URL(location);
  url.searchParams.set('v', i + 1);
  history.replaceState(null, '', url);
  mount(i);
}

items.forEach((el, i) => el.addEventListener('click', () => setActive(modes[i])));
replay?.addEventListener('click', () => mount(current));

document.addEventListener('keydown', (e) => {
  if (/^(INPUT|TEXTAREA|SELECT)$/.test(e.target.tagName) || e.target.isContentEditable) return;
  if (e.metaKey || e.ctrlKey || e.altKey) return;
  const num = parseInt(e.key, 10);
  if (num === 1 || num === 2) setActive(modes[num - 1]);
  else if (e.key === 'ArrowRight' || e.key === 'ArrowLeft') setActive(current === 0 ? 2 : 0);
  else if (e.key === 'r' || e.key === 'R') mount(current);
});

const requested = parseInt(new URLSearchParams(location.search).get('v'), 10);
setActive(modes.includes(requested - 1) ? requested - 1 : defaults[page]-1);
