import { expectGoodLayout } from '../support/browser/layout.js';
import { expect, test } from '../support/browser/test.js';

// These pages are written here, so no one has to be signed in.
test.use({ storageState: { cookies: [], origins: [] } });

const STYLE = `<style>
  body { margin: 0; font: 16px sans-serif; }
  section { margin: 20px; padding: 20px; width: 300px; }
  .screen-reader { position: absolute; width: 1px; height: 1px; overflow: hidden; }
</style>`;

const RULES = [
  'the page does not scroll sideways',
  'every button and pill sits inside its card',
  "no control's text is cut off",
  "no button's label wraps onto a second line",
];

const BAD_PAGES = [
  {
    fault: 'a table wider than a phone scrolls the page sideways',
    body: '<div style="width: 600px">Wide</div><section><button>Save</button></section>',
    rule: RULES[0],
    screens: ['phone'],
    says: 'content 600 px, screen 390 px',
  },
  {
    fault: 'main clips a table wider than a phone',
    body: `<main style="overflow-x: hidden"><div style="width: 600px">Wide</div>
      <section><button>Save</button></section></main>`,
    rule: RULES[0],
    screens: ['phone'],
    says: 'content 600 px, screen 390 px (main)',
  },
  {
    fault: 'a button hangs out of its card',
    body: '<section><button style="margin-left: 280px; width: 60px">Save</button></section>',
    rule: RULES[1],
    screens: ['laptop', 'phone'],
    says: '"Save" (button)',
  },
  {
    fault: 'a button hangs out of a rounded box inside a wider section',
    body: `<section><div class="rounded-box" style="width: 100px">
      <button style="margin-left: 80px; width: 60px">Save</button></div></section>`,
    rule: RULES[1],
    screens: ['laptop', 'phone'],
    says: '"Save" (button)',
  },
  {
    fault: 'a pill hangs out of its card',
    body: `<section><button>Save</button>
      <span class="badge" style="position: absolute; left: 340px; width: 40px">Free</span>
    </section>`,
    rule: RULES[1],
    screens: ['laptop', 'phone'],
    says: '"Free" (span)',
  },
  {
    fault: 'a button cuts its text off',
    body: `<section><button style="width: 60px; overflow: hidden; white-space: nowrap">
      Download the report</button></section>`,
    rule: RULES[2],
    screens: ['laptop', 'phone'],
    says: '"Download the report" (button)',
  },
  {
    fault: 'a button is too low for its text',
    body: '<section><button style="height: 10px; overflow: hidden">Save</button></section>',
    rule: RULES[2],
    screens: ['laptop', 'phone'],
    says: '"Save" (button)',
  },
  {
    fault: 'a text box is too narrow for what it holds',
    body: '<section><input style="width: 60px" value="A name that does not fit"></section>',
    rule: RULES[2],
    screens: ['laptop', 'phone'],
    says: '"A name that does not fit" (input)',
  },
  {
    fault: 'the label of a button wraps',
    body: '<section><button style="width: 80px">Refresh Token</button></section>',
    rule: RULES[3],
    screens: ['laptop', 'phone'],
    says: '"Refresh Token" (button) has 2 lines',
  },
];

for (const { fault, body, rule, screens, says } of BAD_PAGES) {
  test(`the layout check fails when ${fault}`, async ({ page }) => {
    await page.setContent(STYLE + body);
    const failure = await expectGoodLayout(page).then(() => '', (error) => error.message);

    expect(RULES.filter((name) => failure.includes(name)), 'the rules it names').toEqual([rule]);
    expect(['laptop', 'phone'].filter((name) => failure.includes(`${name} `)), 'the screens')
      .toEqual(screens);
    expect(failure).toContain(says);
  });
}

test('the layout check fails when an open dialog scrolls sideways', async ({ page }) => {
  await page.setContent(`${STYLE}<section><button>Upload</button></section>
    <div role="dialog" style="position: fixed; inset: 0; overflow: clip">
      <div class="modal-box" style="width: 380px; overflow: auto">
        <div style="width: 600px">Wide</div><button>Save</button></div></div>`);
  const failure = await expectGoodLayout(page, page.getByRole('dialog'))
    .then(() => '', (error) => error.message);

  expect(RULES.filter((name) => failure.includes(name)), 'the rules it names').toEqual([RULES[0]]);
  expect(failure).toContain('content 600 px, screen 380 px');
});

test('the layout check fails on a page without a control', async ({ page }) => {
  await page.setContent(`${STYLE}<section>Only words</section>`);
  await expect(expectGoodLayout(page)).rejects.toThrow('no visible control');
});

test('the layout check passes a good page and puts the screen size back', async ({ page }) => {
  await page.setViewportSize({ width: 1000, height: 700 });
  await page.setContent(`${STYLE}
    <section>
      <h2>Porch lights <span class="badge">Free</span></h2>
      <p>A long line of words with <a href="/docs">a link that wraps with its paragraph</a>.</p>
      <button>Refresh Token<span class="screen-reader"> for the porch light</span></button>
      <button><b>Save</b> <small>now</small></button>
      <input value="Porch light 1"> <input type="checkbox">
      <select><option>Every hour</option></select>
      <textarea>Two words</textarea>
    </section>
    <dialog><button style="width: 20px">A closed dialog</button></dialog>`);
  await expectGoodLayout(page);
  expect(page.viewportSize()).toEqual({ width: 1000, height: 700 });
});
