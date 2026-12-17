// Synthetic protocol responses only. No live invitations are issued.
const assert = require('node:assert/strict');
const { createHarness } = require('./fixture-harness.cjs');

async function verify() {
  const h = await createHarness({origin: process.env.PADMIN_FIXTURE_ORIGIN, pasionPublicUrl:'https://id.example.test/auth'});
  const page = h.page;
  const button = name => page.getByRole('button', {name, exact:true});
  const status = text => page.locator('.page .status').filter({hasText:text}).first().waitFor();
  const users = new Set(['louise']);
  const accounts = new Set();
  const user = name => ({name:'@'+name+':example.test'});
  const account = name => ({json:{data:{id:name,attributes:{username:name}}}});
  const missing = {status:404,json:{error:'not found'}};
  h.route('GET','/_palpo/admin/v1/registration-policy',()=>({json:{authority:'delegated'}}));
  h.route('GET','/_palpo/admin/v2/users',()=>({json:{users:[...users].map(user),total:users.size}}));
  h.route('GET',/\/v2\/users\/[^/]+$/, r=>{
    const name = decodeURIComponent(r.path).split('@').pop().split(':')[0];
    return users.has(name) ? {json:user(name)} : missing;
  });
  h.route('GET',/\/users\/by-username\/[^/]+$/, r=>{
    const name = r.path.split('/').pop();
    return accounts.has(name) ? account(name) : missing;
  });
  h.route('POST',/\/api\/admin\/v1\/users$/, r=>{
    users.add(r.body.username);
    accounts.add(r.body.username);
    return account(r.body.username);
  });
  h.route('POST',/\/users\/link-existing$/, r=>{
    accounts.add(r.body.username);
    return account(r.body.username);
  });
  h.route('POST',/\/users\/[^/]+\/set-password$/,()=>({json:{}}));
  h.route('GET',/\/api\/admin\/v1\/users\/louise$/,()=>account('louise'));
  h.route('POST',/\/users\/louise\/reset-password$/,()=>({json:{sessions_terminated:0}}));
  h.route('GET', /\/api\/admin\/v1\/users$/,()=>({json:{data:[account('louise').json.data],meta:{count:1}}}));
  let policyMode = null, revision = 0, legacy = true;
  const policy = () => ({
    registration_mode: policyMode || 'open', override_mode: policyMode, revision,
    password_login_enabled:true, password_registration_enabled:policyMode!=='closed',
    registration_token_required:policyMode==='invite_only'
  });
  const policyPath = /\/api\/admin\/v1\/registration-policy$/;
  h.route('GET',policyPath,()=>legacy ? missing : {json:policy()});
  h.route('PATCH',policyPath,r=>{
    if (r.body.revision!==revision) return {status:409,json:{error:'conflict'}};
    revision++;
    policyMode = r.body.registration_mode==='inherit' ? null : r.body.registration_mode;
    return {json:policy()};
  });
  let roomLegacy = true, roomMode = 'inherit', roomRev = 0;
  const roomPath = '/_palpo/admin/v1/room-creation-policy';
  const roomState = () => ({mode:roomMode,revision:roomRev,allow_encryption:true,
    private_room_creation:roomMode!=='standard',configured_private_room_creation:true});
  h.route('GET',roomPath,()=>roomLegacy ? missing : {json:roomState()});
  h.route('PUT',roomPath,request=>{
    if(request.body.revision!==roomRev) return {status:409,json:{errcode:'M_INVALID_PARAM',error:'stale'}};
    roomMode=request.body.mode;
    roomRev++;
    return {json:roomState()};
  });
  let readiness = 200;
  h.route('GET', '/_palpo/admin/v1/readiness', () => readiness === 404
    ? {status:404, json:{errcode:'M_UNRECOGNIZED'}}
    : {json:{
        readiness:{ready:false,startup_complete:true,shutting_down:false,database:'timed_out',
          supervised_workers_healthy:true,outbound_worker:{ready:true,restart_count:0}},
        federation_enabled:false,private_room_creation:roomState().private_room_creation
    }});
  h.route('GET', /\/api\/admin\/v1\/site-config$/, () => ({json:policy()}));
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
    await status('This Palpo version uses the server configuration');
    const roomSave = button('Save room policy');
    assert.ok(await roomSave.isDisabled());
    roomLegacy=false;
    await button('Reload room policy').click();
    await page.getByText('Private creation is required for new rooms.',{exact:true}).waitFor();
    const changeRoom = async name => {
      await page.getByRole('combobox',{name:'Room creation mode'}).click();
      await page.getByRole('option',{name,exact:true}).click();
      page.once('dialog',d=>d.accept());
      await roomSave.click();
    };
    await changeRoom('Standard rules');
    await status('Private room creation policy: false');
    assert.equal(roomMode,'standard');
    roomRev++;
    await changeRoom('Require private rooms');
    await status('Room policy changed elsewhere');
    assert.ok(await roomSave.isDisabled());
    await button('Reload room policy').click();
    await page.getByText('Standard room creation rules apply.',{exact:true}).waitFor();
    await changeRoom('Require private rooms');
    await status('Private room creation policy: true');
    assert.equal(roomMode,'private');
    await changeRoom('Server default');
    await status('Room policy saved');
    assert.equal(roomMode,'inherit');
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
    await page.locator('.list-pagination').getByText('1 result',{exact:true}).waitFor();
    assert.equal(await page.getByText(/Total matching accounts/).count(),0);
    const mode = page.getByRole('combobox',{name:'Registration mode'});
    const save = button('Save registration');
    const reload = button('Reload registration');
    await status('This Pasion version does not support');
    assert.ok(await save.isDisabled());
    legacy = false;
    await reload.click();
    await page.getByText(/Public registration is open/).first().waitFor();
    const choose = async name => {
      await mode.click();
      await page.getByRole('option',{name,exact:true}).click();
      page.once('dialog',d=>d.accept());
      await save.click();
    };
    await choose('Closed');
    await status('Registration policy saved');
    assert.equal(policyMode,'closed');
    revision++;
    await choose('Open');
    await status('Registration changed elsewhere');
    assert.ok(await save.isDisabled());
    await reload.click();
    await page.getByText(/Public registration is closed/).first().waitFor();
    await choose('Server default');
    await page.getByText(/Public registration is open/).first().waitFor();
    assert.equal(policyMode,null);
    await choose('Invitation only');
    await page.getByText(/New members need a valid invitation/).first().waitFor();
    assert.equal(policyMode,'invite_only');
    const hide = button('Hide invitation link');
    assert.equal(await hide.count(),0);
    const revoke = button('Revoke invitation');
    const id = page.getByRole('textbox',{name:'Invitation ID to revoke'});
    const inputBox = await id.boundingBox();
    const revokeBox = await revoke.boundingBox();
    assert.ok(Math.abs(inputBox.y-revokeBox.y)<2);
    await button('Create invitation').click();
    await status('Invitation created');
    assert.equal(issued.usage_limit, 1);
    assert.ok(Math.abs(Date.parse(issued.expires_at) - Date.now() - 86400000) < 60000);
    const link = page.getByText('https://id.example.test/auth/register#invite=synthetic%2Bcode', {exact:true});
    await link.waitFor();
    await page.setViewportSize({width:320,height:700});
    assert.ok(await page.locator('.invitations').evaluate(el=>el.scrollWidth<=el.clientWidth));
    await hide.click();
    await link.waitFor({state:'hidden'});
    assert.equal(await id.inputValue(),'sample');
    await page.setViewportSize({width:1440,height:1000});
    page.once('dialog', dialog => dialog.accept());
    await revoke.click();
    await status('Invitation revoked');
    await link.waitFor({state:'hidden'});
    await h.navigate('/users/create');
    await page.getByLabel('Username',{exact:true}).fill('newmember');
    await page.getByLabel('Password',{exact:true}).fill('Synthetic!Password123');
    await button('Create user').click();
    await status('Sign-in account linked');
    await h.navigate('/users');
    await button('Import CSV').click();
    await page.getByLabel('CSV content: id,displayname,password,admin,deactivated',{exact:true})
      .fill('id,displayname,password,admin,deactivated\nlouise,,Ignored123!,false,false\ncsvmember,,Synthetic!Password123,false,false');
    page.once('dialog', dialog => dialog.accept());
    await button('Import users').click();
    await page.getByText(/1 created, 1 existing users skipped/).first().waitFor();
    await page.keyboard.press('Escape');
    await button('Find unlinked on this page').click();
    await status('1 without sign-in accounts');
    await button('User details').click();
    await status('Sign-in account not linked');
    page.once('dialog', dialog => dialog.accept());
    await button('Link sign-in account').click();
    await page.waitForURL(/\/pasion\/accounts\/louise$/);
    await page.getByLabel('New password',{exact:true}).fill('Changed!Password123');
    page.once('dialog', dialog => dialog.accept());
    await button('Reset password').click();
    await status('Password changed');
    assert.deepEqual([...accounts],['newmember','csvmember','louise']);
    assert.deepEqual(h.requests.filter(r=>r.path.endsWith('/link-existing')).map(r=>r.body),[{username:'louise'}]);
    assert.equal(h.requests.filter(r=>r.path.endsWith('/set-password')).length,2);
    assert.ok(!h.requests.some(r=>r.method==='PUT' && r.path.includes('/v2/users/')));
    h.assertNoErrors();
    assert.deepEqual(h.unhandled, []);
    console.log('Readiness, room policies, invitations, member creation, CSV and linking passed');
  } catch (e) {
    console.error(await page.locator('.page .status').allTextContents());
    throw e;
  } finally {
    await h.close();
  }
}

verify().then(() => process.exit(0)).catch(e => { console.error(e); process.exit(1); });
