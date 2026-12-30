import { writeFile } from 'node:fs/promises';
import { join } from 'node:path';
import { createFlock, signUpAndSignIn } from './customer.js';
import { test } from './test.js';

test('a customer signs up and creates the flock the page tests share', async ({
  page, context,
}) => {
  await test.step('they sign up, verify their address and sign in', async () => {
    await signUpAndSignIn(page);
  });

  await test.step('they create a flock', async () => {
    await createFlock(page, 'Porch lights');
  });

  await test.step('their session is kept for the page tests', async () => {
    const file = join(process.env.TEST_RUN_DIR, 'shared-customer.json');
    // It holds a session, so only this user may read it.
    await writeFile(file, JSON.stringify(await context.storageState()), { mode: 0o600 });
  });
});
