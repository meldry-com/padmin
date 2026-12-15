const assert=require('node:assert/strict');
const fs=require('node:fs');
const {createHarness,CACHE}=require('./fixture-harness.cjs');
async function checkSidebar(page) {
 const links=await page.locator('.sidebar .nav-link').evaluateAll(items=>items.map(item=>{
  const icon=getComputedStyle(item,'::before');
  return {label:item.textContent,path:item.pathname,mask:icon.maskImage,
   size:[icon.width,icon.height],overflow:item.scrollWidth-item.clientWidth};
 }));
 assert.equal(links.length,22);
 assert.equal(new Set(links.map(item=>item.mask)).size,links.length);
 for(const item of links){
  assert.match(item.mask,/^url\(/,item.path);
  assert.deepEqual(item.size,['18px','18px'],item.path);
  assert.ok(item.overflow<=1,item.path);
 }
 assert.ok(!links.some(item=>/\/(pasion\/accounts|users\/known)$/.test(item.path)));
 assert.equal(await page.locator('.sidebar').getByText('Pasion',{exact:true}).count(),0);
}
(async()=>{
 const mounted=await createHarness({prefix:'/admin'});
 try{
  await mounted.login();
  const page=mounted.page;
  await mounted.navigate('/users/known');
  await page.locator('.user-tabs a[href="/admin/pasion/accounts"]').click();
  await page.waitForURL(mounted.baseURL+'/pasion/accounts');
  assert.equal(await page.locator('.sidebar .active').innerText(),'Users');
  assert.equal(await page.locator('.user-tabs .tab-active').innerText(),'Sign-in accounts');
  await checkSidebar(page);
  await page.getByRole('button',{name:'Toggle sidebar width'}).click();
  await page.locator('.shell.compact').waitFor();
  await checkSidebar(page);
  await page.setViewportSize({width:320,height:640});
  await page.getByRole('button',{name:'Toggle navigation'}).click();
  await page.locator('.sidebar.open .sidebar-section-label').first().waitFor();
  await checkSidebar(page);
  mounted.assertNoErrors();
 }finally{await mounted.close();}
 const h=await createHarness();const p=h.page;const passed=[];
 const button=name=>p.getByRole('button',{name,exact:true});
 const settle=()=>p.waitForTimeout(120);
 const stats=()=>p.evaluate(async()=>JSON.parse((await import('/pkg/padmin.js')).stats()));
 try{
  await h.login();await p.getByText('Fixture (@fixture:example.test)',{exact:true}).waitFor();
  await checkSidebar(p);
  const rows=p.getByRole('combobox',{name:'Rows per page'});
  await h.navigate('/users');
  assert.equal(await p.locator('select:visible').count(),0);
  await rows.click();
  await p.keyboard.press('ArrowDown');
  await p.keyboard.press('Enter');
  await rows.getByText('50',{exact:true}).waitFor();
  await rows.click();
  await p.keyboard.press('Escape');
  assert.equal(await rows.getAttribute('aria-expanded'),'false');
  for(const icon of ['.desktop-toggle','.theme-toggle','.notifications>button']){
   assert.equal(await p.locator('.header '+icon).evaluate(el=>getComputedStyle(el,'::before').width),'18px');
  }
  passed.push('Distinct sidebar icons and concise labels at root and under /admin, including compact and mobile layouts');
  await button('Toggle sidebar width').click();await p.locator('.shell.compact').waitFor();await button('Toggle sidebar width').click();await h.navigate('/users/create');
  const editor=p.getByRole('textbox',{name:'Display name',exact:true});
  await editor.fill('🙂 composition test');
  await editor.evaluate(el=>{window.retainedEditor=el;el.focus();el.setSelectionRange(2,5);});
  await p.getByRole('combobox',{name:'Language',exact:true}).click();await p.getByRole('option',{name:'中文',exact:true}).click();await p.getByRole('heading',{name:'创建用户',exact:true}).waitFor();
  assert.equal(await p.evaluate(()=>window.retainedEditor.isConnected),true);
  assert.equal(await p.evaluate(()=>window.retainedEditor.value),'🙂 composition test');
  assert.deepEqual(await p.evaluate(()=>[window.retainedEditor.selectionStart,window.retainedEditor.selectionEnd]),[2,5]);
  fs.writeFileSync(CACHE+'/create-user-zh.aria.txt',await p.getByRole('main').ariaSnapshot());
  await p.evaluate(()=>{const el=window.retainedEditor;el.dispatchEvent(new CompositionEvent('compositionstart',{bubbles:true,data:''}));el.value='🙂中文输入';el.setSelectionRange(4,4);el.dispatchEvent(new InputEvent('input',{bubbles:true,data:'中文',inputType:'insertCompositionText',isComposing:true}));});
  await settle();assert.equal(await p.evaluate(()=>window.retainedEditor.isConnected&&window.retainedEditor.value==='🙂中文输入'),true);
  await p.evaluate(()=>window.retainedEditor.dispatchEvent(new CompositionEvent('compositionend',{bubbles:true,data:'中文'})));
  await p.getByRole('combobox',{name:'Language',exact:true}).click();await p.getByRole('option',{name:'English',exact:true}).click();await p.getByRole('heading',{name:'Create user',exact:true}).waitFor();
  passed.push('Language bindings update existing controls, preserving identity, value and UTF-16 selection');
  await button('Dark').click();await p.locator('.padmin.dark').waitFor();
  await button('Light').click();await p.locator('.padmin.light').waitFor();
  assert.equal(await button('High contrast').count(),0);
  assert.equal(await button('Keyboard shortcuts').count(),0);
  await editor.focus();await p.keyboard.type('gu');assert.match(p.url(),/users\/create$/);
  await p.locator('.page h1').click();
  await p.keyboard.press('?');await settle();
  assert.equal(await p.getByRole('dialog').count(),0);
  await p.keyboard.type('gu');await p.waitForURL(h.baseURL+'/users');
  passed.push('Theme, keyboard chords and editing-target exclusion');
  await p.waitForTimeout(5200);assert.match(await p.getByRole('link',{name:'Users',exact:true}).getAttribute('class'),/active/);const baseline=await stats();
  for(let i=0;i<12;i++){await h.navigate('/rooms');await h.navigate('/users');}
  for(let i=0;i<2;i++){for(const path of ['/pasion/accounts','/pasion/upstream-providers','/pasion/personal-sessions','/appservices','/registration-tokens'])await h.navigate(path);await h.navigate('/users');}
  await p.waitForTimeout(5200);const after=await stats();
  for(const key of ['tasks','handlers','queries','owners','nodes'])assert.ok(after[key]<=baseline[key]+3,`${key}: ${baseline[key]} -> ${after[key]}`);
  passed.push('Repeated route disposal restores bounded live task/handler/Owner/node counts');
  h.route('GET','/_palpo/admin/v1/event_reports',()=>({json:{event_reports:[{id:1,received_ts:1,user_id:'@report:example.test',room_id:'!fixture:example.test',event_id:'$fixture',reason:'Fixture review',score:0}],total:1}}));
  await h.navigate('/settings/notifications');
  await p.getByRole('checkbox',{name:'Report filed',exact:true}).uncheck();
  const count=(await stats()).notifications;
  await h.navigate('/reports');await button('Refresh / Retry').click();await settle();
  assert.equal((await stats()).notifications,count);
  await h.navigate('/settings/notifications');await p.getByRole('checkbox',{name:'Report filed',exact:true}).check();
  await h.navigate('/reports');
  for(let i=0;i<55;i++){await button('Refresh / Retry').click();await settle();}
  assert.equal((await stats()).notifications,50);
  await button('Dark').click();await p.locator('.padmin.dark').waitFor();
  const bell=p.locator('.notifications>button');
  const menu=p.locator('.notification-list');
  await bell.click();await menu.waitFor();
  assert.equal(await menu.locator('.notification-item').count(),50);
  await menu.screenshot({path:CACHE+'/notifications-populated.png'});
  await button('Mark all read').click();
  await button('Mark all read').waitFor({state:'detached'});
  assert.equal(await menu.locator('.unread').count(),0);
  await button('Clear notifications').click();
  await menu.getByText('No notifications',{exact:true}).waitFor();
  assert.equal(await menu.locator('button').count(),0);
  await p.keyboard.press('Escape');await menu.waitFor({state:'detached'});
  await h.navigate('/pasion/upstream-providers');
  const form=p.locator('.provider-editor');
  const fields=form.locator('.provider-field');
  await fields.first().waitFor();
  assert.equal(await form.getByText('issuer',{exact:true}).count(),1);
  const heading=await p.locator('.page h1').boundingBox();
  assert.ok(Math.abs((await form.boundingBox()).x-heading.x)<2);
  assert.equal((await fields.nth(0).boundingBox()).y,(await fields.nth(1).boundingBox()).y);
  await p.screenshot({path:CACHE+'/oauth-providers.png'});
  await button('Save provider').scrollIntoViewIfNeeded();
  await button('Save provider').waitFor();
  await p.screenshot({path:CACHE+'/provider-actions.png'});
  await p.setViewportSize({width:360,height:780});await settle();
  assert.ok((await fields.nth(1).boundingBox()).y>(await fields.nth(0).boundingBox()).y);
  assert.ok(await form.evaluate(el=>el.scrollWidth<=el.clientWidth+1));
  await bell.click();await menu.waitFor();
  const box=await menu.boundingBox();
  assert.ok(box.x>=0 && box.x+box.width<=360);
  await p.screenshot({path:CACHE+'/notifications-mobile.png'});
  await p.mouse.click(15,430);await menu.waitFor({state:'detached'});
  passed.push('Provider fields align responsively and notification actions reflect unread and empty states');
  passed.push('Notification preferences act immediately; application history stays at 50 entries');
  await p.setViewportSize({width:390,height:844});await settle();
  assert.ok(await p.evaluate(()=>document.documentElement.scrollWidth<=innerWidth+2));
  await button('Toggle navigation').click();await p.locator('.sidebar.open').waitFor();await p.getByRole('link',{name:'Users',exact:true}).click();await p.waitForURL(h.baseURL+'/users');await p.locator('.sidebar.open').waitFor({state:'detached'});
  await button('Toggle navigation').click();await p.getByRole('button',{name:'Close navigation',exact:true}).click({position:{x:385,y:600}});await p.locator('.sidebar.open').waitFor({state:'detached'});
  await p.screenshot({path:CACHE+'/shell-narrow.png',fullPage:true});
  await p.setViewportSize({width:1440,height:1000});
  assert.equal(await p.getByRole('link',{name:'Users',exact:true}).getAttribute('href'),'/users');
  const popup=h.context.waitForEvent('page');await p.getByRole('link',{name:'Rooms',exact:true}).click({modifiers:['Control']});const tab=await popup;await tab.waitForLoadState();assert.match(tab.url(),/rooms$/);await tab.close();assert.match(p.url(),/users$/);
  passed.push('Mobile drawer closes after navigation/backdrop; modified links open a separate tab without changing the current route');
  await p.locator('.notifications>button').click();
  await p.locator('.notification-list').waitFor();
  await p.evaluate(async()=>{const app=await import('/pkg/padmin.js');app.unmount();if(app.stats()!=='null')throw Error('not unmounted');app.mount();});
  await p.locator('.sidebar').waitFor();
  assert.equal(await p.locator('.notification-list').count(),0);
  await p.goto(h.baseURL+'/unknown-path');await p.getByRole('heading',{name:'Page not found',exact:true}).waitFor();await p.getByText('404',{exact:true}).waitFor();await button('Go to Dashboard').click();await p.waitForURL(h.baseURL+'/');
  passed.push('Narrow layout has no page overflow; remount revalidates the tab session and resets open panels');
  h.assertNoErrors();fs.writeFileSync(CACHE+'/browser-shell-results.json',JSON.stringify({passed,baseline,after,errors:h.errors},null,2));console.log(passed.join('\n'));
 }finally{await h.close();}
})().then(()=>process.exit(0)).catch(e=>{console.error(e);process.exit(1);});
