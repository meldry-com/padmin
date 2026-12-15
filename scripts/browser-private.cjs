// Synthetic protocol responses only. No live invitations are issued.
const assert = require('node:assert/strict');
const { createHarness } = require('./fixture-harness.cjs');

async function verify() {
  const h = await createHarness({origin: process.env.PADMIN_FIXTURE_ORIGIN, pasionPublicUrl:'https://id.example.test/auth'});
  const page = h.page;
  const button = name => page.getByRole('button', {name, exact:true});
  const status = text => page.locator('.page .status').filter({hasText:text}).first().waitFor();
  let readiness = 200;
  h.route('GET', '/_palpo/admin/v1/readiness', () => readiness === 404
    ? {status:404, json:{errcode:'M_UNRECOGNIZED'}}
    : {json:{
        readiness:{ready:false,startup_complete:true,shutting_down:false,database:'timed_out',
          supervised_workers_healthy:true,outbound_worker:{ready:true,restart_count:0}},
        federation_enabled:false,private_room_creation:true
    }});
  h.route('GET', /\/api\/admin\/v1\/site-config$/, () => ({json:{
    registration_mode:'invite_only', password_registration_enabled:true, registration_token_required:true
  }}));
  h.route('GET', '/_missing/status', () => ({status:404, json:{errcode:'M_UNRECOGNIZED'}}));
  let issued;
  h.route('POST', /\/api\/admin\/v1\/user-registration-tokens$/, request => {
    issued = request.body;
    return {status:201,json:{data:{id:'sample',attributes:{...issued,token:'synthetic+code'}}}};
  });
  h.route('POST', /\/user-registration-tokens\/sample\/revoke$/, () => ({json:{}}));
  try {
    await h.login();
    await h.navigate('/server-status');
    await status('Server: Not ready');
    await status('Database: timed_out');
    await status('Federation enabled: false');
    assert.ok(!h.requests.some(r => r.path === '/_palpo/admin/v1/status'));
    const sidecar = page.getByRole('textbox', {name:'Palpo admin sidecar URL',exact:true});
    await sidecar.fill('/_missing');
    await button('Refresh / Retry').click();
    await status('Sidecar /status was not found (404)');
    await status('Database: timed_out');
    await sidecar.fill('');
    readiness = 404;
    await button('Refresh / Retry').click();
    await status('This server does not report readiness.');
    assert.equal(await page.getByText(/Database: timed_out/).count(), 0);
    await h.navigate('/pasion/accounts');
    await button('Create invitation').click();
    await status('Invitation created');
    assert.equal(issued.usage_limit, 1);
    assert.ok(Math.abs(Date.parse(issued.expires_at) - Date.now() - 86400000) < 60000);
    const link = page.getByText('https://id.example.test/auth/register#invite=synthetic%2Bcode', {exact:true});
    await link.waitFor();
    page.once('dialog', dialog => dialog.accept());
    await button('Revoke invitation').click();
    await status('Invitation revoked');
    await link.waitFor({state:'hidden'});
    h.assertNoErrors();
    assert.deepEqual(h.unhandled, []);
    console.log('Readiness, legacy fallback, invitation and revocation passed');
  } catch (e) {
    console.error(await page.locator('.page .status').allTextContents());
    throw e;
  } finally {
    await h.close();
  }
}

verify().then(() => process.exit(0)).catch(e => { console.error(e); process.exit(1); });
