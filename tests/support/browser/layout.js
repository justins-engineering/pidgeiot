import { test } from './test.js';

const SCREENS = [
  { name: 'laptop', width: 1280, height: 800 },
  { name: 'phone', width: 390, height: 844 },
];

// Runs in the page, so it can use nothing from this file. `area` is null for the whole page.
async function measure(area) {
  const TOLERANCE = 1;
  const BUTTONS = 'button, .btn';
  const PILLS = '.badge';
  const OTHER_CONTROLS =
    'a[href], select, input, textarea, [role=tab], [role=button]';
  // These show no text of their own.
  const NO_TEXT = ['checkbox', 'radio', 'range', 'color', 'image'];
  const CARDS = 'section, .card, .rounded-box, .modal-box, dialog';

  const faults = [];
  const withoutCard = [];

  // Text for screen readers only is kept in a box of one pixel.
  const visible = (element) => {
    const box = element.getBoundingClientRect();
    return box.width > 1 && box.height > 1 &&
      element.checkVisibility({ opacityProperty: true, visibilityProperty: true });
  };
  const find = (selector) => [...(area ?? document).querySelectorAll(selector)].filter(visible);
  const label = (element) => {
    const text = element.innerText || element.value || element.placeholder ||
      element.getAttribute('aria-label') || '';
    return `"${text.trim().replace(/\s+/g, ' ').slice(0, 60)}" (${element.localName})`;
  };
  const edges = (box) =>
    [box.left, box.top, box.right, box.bottom].map((edge) => Math.round(edge)).join(', ');

  // A resize can start transitions, and a late font changes every width.
  await document.fonts.ready;
  await new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(done)));
  await Promise.allSettled(document.getAnimations()
    .filter((animation) => animation.playState === 'running' &&
      Number.isFinite(animation.effect.getComputedTiming().endTime))
    .map((animation) => animation.finished));

  // The dashboard's main clips what is too wide, and a dialog scrolls on its own. The document
  // alone shows neither.
  const dialog = area ? [area, ...area.querySelectorAll('.modal-box')] : [];
  for (const box of [document.documentElement, ...document.querySelectorAll('main'), ...dialog]) {
    if (box.scrollWidth > box.clientWidth + TOLERANCE) {
      faults.push('the page does not scroll sideways: ' +
        `content ${box.scrollWidth} px, screen ${box.clientWidth} px (${box.localName})`);
    }
  }

  for (const element of find(`${BUTTONS}, ${PILLS}`)) {
    const card = element.parentElement.closest(CARDS);
    if (!card) {
      withoutCard.push(label(element));
      continue;
    }
    const inner = element.getBoundingClientRect();
    const outer = card.getBoundingClientRect();
    let { top, bottom } = outer;
    // A dialog higher than the screen scrolls, and holds what is scrolled out of sight too.
    if (area && ['auto', 'scroll'].includes(getComputedStyle(card).overflowY)) {
      top -= card.scrollTop;
      bottom = Math.max(bottom, top + card.scrollHeight);
    }
    if (inner.left < outer.left - TOLERANCE || inner.top < top - TOLERANCE ||
        inner.right > outer.right + TOLERANCE || inner.bottom > bottom + TOLERANCE) {
      faults.push(`every button and pill sits inside its card: ${label(element)} ` +
        `at ${edges(inner)}, card at ${edges(outer)} (left, top, right, bottom)`);
    }
  }

  // An inline link has no box to measure, and it wraps with its paragraph.
  const controls = find(`${BUTTONS}, ${PILLS}, ${OTHER_CONTROLS}`).filter((element) =>
    !NO_TEXT.includes(element.type) && getComputedStyle(element).display !== 'inline');
  for (const element of controls) {
    if (element.scrollWidth > element.clientWidth + TOLERANCE ||
        element.scrollHeight > element.clientHeight + TOLERANCE) {
      faults.push(`no control's text is cut off: ${label(element)} ` +
        `needs ${element.scrollWidth}x${element.scrollHeight} px, ` +
        `has ${element.clientWidth}x${element.clientHeight} px`);
    }
  }

  for (const element of find(BUTTONS)) {
    const rects = [];
    const texts = document.createTreeWalker(element, NodeFilter.SHOW_TEXT);
    while (texts.nextNode()) {
      const text = texts.currentNode;
      if (!text.data.trim() || !visible(text.parentElement)) continue;
      const range = document.createRange();
      range.selectNodeContents(text);
      rects.push(...[...range.getClientRects()].filter((rect) => rect.width > 0));
    }
    rects.sort((a, b) => a.top - b.top);
    let lines = 0;
    let lineBottom = -Infinity;
    for (const rect of rects) {
      // Tight lines overlap a little, so a rectangle is placed by its middle.
      if ((rect.top + rect.bottom) / 2 > lineBottom) {
        lines += 1;
        lineBottom = rect.bottom;
      }
    }
    if (lines > 1) {
      faults.push(`no button's label wraps onto a second line: ${label(element)} ` +
        `has ${lines} lines`);
    }
  }

  if (controls.length === 0) faults.push('no visible control, so nothing was checked');
  return { faults, withoutCard };
}

/**
 * Fails unless the page keeps the four layout rules of docs/testing.md on a laptop and a phone
 * screen. Call it once the page shows what the test waits for. With `area`, such as an open
 * dialog, only the buttons, pills and controls inside it are measured.
 */
export async function expectGoodLayout(page, area) {
  await test.step('the page keeps the four layout rules on a laptop and a phone', async () => {
    const before = page.viewportSize();
    const faults = [];
    try {
      for (const { name, width, height } of SCREENS) {
        await page.setViewportSize({ width, height });
        const found = await page.evaluate(measure, (await area?.elementHandle()) ?? null);
        faults.push(...found.faults.map((fault) => `${name} ${width}x${height}: ${fault}`));
        for (const control of found.withoutCard) {
          console.log(`${name}: ${control} has no card around it, so its place was not checked`);
        }
      }
    } finally {
      await page.setViewportSize(before);
    }
    if (faults.length > 0) throw new Error(`Layout rules broken:\n${faults.join('\n')}`);
  });
}
