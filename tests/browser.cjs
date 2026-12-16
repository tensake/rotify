// Optional Playwright regression test. Uses only disposable browser and DB files.
const {chromium} = require('playwright');
const {spawn} = require('node:child_process');
const {once} = require('node:events');
const fs = require('node:fs');
const path = require('node:path');
const assert = require('node:assert/strict');
const {createServer} = require('node:http');

const folder = fs.mkdtempSync(path.join(require('node:os').tmpdir(),'rotify-test-'));
let server, base, browser;
const errors = [];
const callbacks = [];
const hook = createServer(async (req,res) => {
  let body = '';
  for await (const chunk of req) body += chunk;
  callbacks.push({key:req.headers['idempotency-key'],body:JSON.parse(body)});
  res.writeHead(callbacks.length===1 ? 503 : 204).end();
});

async function start() {
  const env = {...process.env, ROTIFY_BIND:base ? new URL(base).host : '127.0.0.1:0', ROTIFY_DB:'test.db'};
  for (const key of ['ROTIFY_ADMIN_PASSWORD','ROTIFY_PUBLIC_URL']) delete env[key];
  env.ROTIFY_WEBHOOKS = JSON.stringify({build:`http://127.0.0.1:${hook.address().port}/response`});
  server = spawn(path.resolve(process.env.ROTIFY_TEST_BIN || path.join(__dirname,'../target/release/rotify')),[],{
    cwd:folder,env,stdio:['ignore','pipe','inherit']
  });
  const [line] = await once(server.stdout,'data');
  base = line.toString().split(' ')[1];
}
async function stop() {
  server.kill();
  await once(server,'exit');
}
async function reopen() {
  browser = await chromium.launchPersistentContext(path.join(folder,'chromium'),{
    executablePath:process.env.CHROMIUM_PATH
  });
  const page = browser.pages()[0];
  page.setDefaultTimeout(8000);
  page.on('pageerror',e=>errors.push(e.message));
  await page.goto(base);
  return page;
}
async function checkDashboardHeight(page) {
  const sizes = await page.evaluate(() => {
    // Password managers can append a notification host directly to the page.
    const prompt = document.createElement('div');
    prompt.style.height = '320px';
    const measure = () => {
      const bounds = document.querySelector('main').getBoundingClientRect();
      const sidebar = document.querySelector('#sidebar').getBoundingClientRect();
      return {
        top:bounds.top, bottom:bounds.bottom, viewport:window.innerHeight,
        sidebarBottom:sidebar.height ? sidebar.bottom : bounds.bottom
      };
    };
    document.body.append(prompt);
    const after = measure();
    document.body.prepend(prompt);
    const before = measure();
    prompt.remove();
    return [after,before];
  });
  for (const {top,bottom,viewport,sidebarBottom} of sizes) {
    assert.equal(top,0);
    assert.equal(bottom,viewport,'An injected prompt must not shrink the inbox');
    assert.equal(sidebarBottom,viewport);
  }
}
async function test() {
  hook.listen(0,'127.0.0.1');
  await once(hook,'listening');
  await start();
  let page = await reopen();
  const code = fs.readdirSync(folder).find(f => f.startsWith('.rotify-setup-'));
  await page.fill('#setupCode',fs.readFileSync(path.join(folder,code),'utf8').trim());
  await page.fill('#username','tester');
  await page.fill('#password','test-password-123');
  await page.click('#signIn');
  const connected = () => page.waitForSelector('#connection:has-text("Connected")');
  await connected();
  const [app] = await page.evaluate(async () => (await fetch('/application')).json());
  async function send(message) {
    const response = await fetch(base+'/message',{
      method:'POST', headers:{'X-Gotify-Key':app.token,'Content-Type':'application/json'},
      body:JSON.stringify({message})
    });
    assert(response.ok);
  }
  await send('startup');
  await page.waitForSelector('article:has-text("startup")');
  // Hold each phase of a reload so an accidental sign-in screen or empty
  // inbox would be visible long enough for the browser to paint it.
  let releaseProfile, releaseHistory;
  const profileReady = new Promise(resolve => {releaseProfile = resolve;});
  const historyReady = new Promise(resolve => {releaseHistory = resolve;});
  await page.route('**/current/user',async route => {
    await profileReady;
    await route.continue();
  },{times:1});
  const startupHistory = url => url.pathname === '/api/history' && url.searchParams.has('appid');
  await page.route(startupHistory,async route => {
    await historyReady;
    await route.continue();
  },{times:1});
  const profileRequested = page.waitForRequest('**/current/user');
  await page.reload();
  await profileRequested;
  assert.equal(await page.locator('#gate').isVisible(),false);
  assert.equal(await page.locator('main').isVisible(),false);
  await page.waitForSelector('#startupStatus:has-text("Connecting to Rotify")');
  const historyRequested = page.waitForRequest(request => startupHistory(new URL(request.url())));
  releaseProfile();
  await historyRequested;
  assert.equal(await page.locator('#gate').isVisible(),false);
  assert.equal(await page.locator('main').isVisible(),false);
  releaseHistory();
  await page.waitForSelector('article:has-text("startup")');
  await connected();
  assert.equal(await page.locator('#startupStatus').isVisible(),false);
  await checkDashboardHeight(page);
  await page.waitForSelector('#alertCard');
  // Chromium headless shell denies OS notification requests unconditionally.
  await page.evaluate(() => {
    Object.defineProperty(Notification,'permission',{get:()=>'granted'});
    Notification.requestPermission = async () => 'granted';
  });
  await page.click('#enableAlerts');
  await page.waitForSelector('#alertCard',{state:'hidden'});
  const slide = async (button,title,direction) => {
    const points = await page.evaluate(async ({button,title}) => {
      const values = [];
      const read = () => {
        const row = document.querySelector('article');
        values.push([row?.getBoundingClientRect().y,getComputedStyle(document.querySelector('#feed')).opacity]);
      };
      read();
      document.querySelector(button).click();
      const start = performance.now();
      while (performance.now()-start<2500) {
        await new Promise(requestAnimationFrame);
        read();
        if (document.querySelector('#title').textContent===title && !document.querySelector('article').getAnimations().length) break;
      }
      return values;
    },{button,title});
    const y = points.map(([v])=>v*direction);
    assert(points.every(([pos,opacity])=>Number.isFinite(pos) && opacity==='1'));
    assert(y.at(-1)-y[0]>45 && y.some(v=>v>y[0]+1 && v<y.at(-1)-1),JSON.stringify(points));
    assert(y.every((v,i)=>!i || v>=y[i-1]-.5),JSON.stringify(points));
  };
  await page.evaluate(()=>Promise.all(document.getAnimations().map(a=>a.finished)));
  await slide('#home','All messages',1);
  await slide('.channelName','general',-1);
  await page.click('#home');
  await page.waitForSelector('#title:has-text("All messages")');
  await page.click('#new');
  await page.fill('#details [name=name]','backups');
  await page.click('#save');
  await page.waitForSelector('#title:has-text("backups")');
  await page.click('#newGroup');
  await page.fill('#groupName','Servers');
  await page.click('#groupForm .primary');
  await page.waitForSelector('.groupEmpty');
  const drag = async (label,selector) => {
    const a = await page.locator('.channelName',{hasText:label}).boundingBox();
    const b = await page.locator(selector).boundingBox();
    await page.mouse.move(a.x+20,a.y+18);
    await page.mouse.down();
    await page.mouse.move(b.x+40,b.y+6,{steps:12});
    await page.mouse.up();
  };
  await drag('backups','.channel[data-id="1"]');
  await page.waitForSelector('#channels>.channel:first-child:has-text("backups")');
  await drag('backups','.groupEmpty');
  await page.waitForSelector('.channel[data-group="1"]:has-text("backups")');
  assert.equal(await page.textContent('#notice'),'');
  await page.reload();
  await connected();
  await page.hover('.channel[data-group="1"]');
  await page.click('[aria-label="Settings for backups"]');
  await page.reload();
  await connected();
  await page.fill('#details [name=description]','Nightly runs');
  await page.click('#save');
  await page.waitForSelector('#channelStatus:has-text("saved")');
  await page.click('[data-panel=integration]');
  const old = await page.inputValue('#token');
  await page.click('#rotate');
  await page.click('#accept');
  await page.waitForSelector('#channelStatus:has-text("revoked")');
  assert.notEqual(old,await page.inputValue('#token'));
  await page.click('#setListener');
  await page.waitForSelector('#listenerToken');
  assert.match(await page.inputValue('#listenerToken'),/^L/);
  await page.click('#revokeListener');
  await page.click('#accept');
  await page.waitForSelector('#listenerDetails',{state:'hidden'});
  await page.keyboard.press('Escape');
  await page.click('#settings');
  assert.equal(await page.inputValue('#details [name=description]'),'Nightly runs');
  await page.goBack();
  await page.click('#rich');
  await page.click('#addButton');
  await page.locator('#buttons input').first().fill('Approve');
  await page.locator('#buttons input').last().fill('approved');
  await page.selectOption('#hook','build');
  await page.click('#customize .primary');
  await page.fill('#text','Deploy the latest build?');
  await page.press('#text','Enter');
  await page.click('.responses button:has-text("Approve")');
  await page.click('.responses button:has-text("Retry")');
  await page.waitForSelector('.responses:has-text("Delivered")');
  assert.equal(callbacks.length,2);
  assert.deepEqual(callbacks[0],callbacks[1]);
  assert.equal(callbacks[0].body.value,'approved');
  assert.equal(callbacks[0].key,callbacks[0].body.eventId);
  await page.reload();
  await connected();
  await page.waitForSelector('.responses:has-text("Delivered")');
  const deploy = page.locator('article:has-text("Deploy the latest build?")');
  await deploy.hover();
  await page.waitForFunction(()=>getComputedStyle(document.querySelector('.messageActions')).opacity==='1');
  await deploy.getByRole('button',{name:'Move to Trash'}).click();
  await deploy.waitFor({state:'detached'});
  await page.click('#trash');
  await deploy.waitFor();
  await page.reload();
  await connected();
  await page.waitForSelector('#title:has-text("Trash")');
  await page.waitForSelector('article[data-trashed] .responses:has-text("Delivered")');
  assert.equal(await deploy.locator('.responses button').count(),0);
  await page.fill('#search','nonexistent');
  await page.waitForSelector('#greeting:has-text("No results")');
  await page.fill('#search','latest build');
  await deploy.getByRole('button',{name:'Restore message'}).click();
  await deploy.waitFor({state:'detached'});
  await page.click('.channelName:has-text("backups")');
  await page.waitForSelector('#title:has-text("backups")');
  await deploy.locator('.responses:has-text("Delivered")').waitFor();
  assert.equal(callbacks.length,2);
  // A late inbox response must not repaint a newly selected channel.
  let release;
  const delayed = new Promise(resolve=>{release=resolve;});
  await page.route('**/message?limit=50',async route=>{
    const response = await route.fetch();
    await delayed;
    await route.fulfill({response});
  },{times:1});
  const request = page.waitForRequest('**/message?limit=50');
  await page.click('#all');
  await request;
  await page.emulateMedia({reducedMotion:'reduce'});
  await page.click('.channelName:has-text("general")');
  await page.waitForSelector('#title:has-text("general")');
  assert.equal(await page.locator('article').evaluate(row=>row.getAnimations().length),0);
  const settled = page.waitForResponse('**/message?limit=50');
  release();
  await settled;
  await page.evaluate(()=>new Promise(requestAnimationFrame));
  assert.equal(await page.locator('article').count(),1);
  assert.equal(await page.textContent('#title'),'general');
  await page.emulateMedia({reducedMotion:'no-preference'});
  await page.click('#preferences');
  await page.fill('#displayName','Test account');
  await page.click('#profileForm button');
  await page.waitForSelector('#settingsStatus:has-text("saved")');
  const image = await page.locator('.profileCard').screenshot();
  const file = page.waitForEvent('filechooser');
  await page.click('#changeAvatar');
  await (await file).setFiles({name:'avatar.png',mimeType:'image/png',buffer:image});
  await page.waitForSelector('#settingsStatus:has-text("updated")');
  await page.setViewportSize({width:375,height:690});
  await checkDashboardHeight(page);
  const {DatabaseSync} = require('node:sqlite');
  const db = new DatabaseSync(path.join(folder,'test.db'));
  db.exec('UPDATE clients SET elevated=0');
  db.close();
  await page.click('[data-panel=devicesPage]');
  await page.fill('#reauthPass','wrong');
  await page.click('#confirmPassword .primary');
  await page.waitForSelector('#reauthError:has-text("Incorrect")');
  await page.fill('#reauthPass','test-password-123');
  await page.click('#confirmPassword .primary');
  await page.waitForSelector('#reauth',{state:'hidden'});
  await page.fill('#device','Phone');
  await page.click('#newClient button');
  await page.waitForSelector('#tokens button:has-text("Copy token")');
  await browser.close();
  await send('while closed');
  page = await reopen();
  await connected();
  await page.waitForSelector('article:has-text("while closed")');
  await page.waitForSelector('#me img');
  assert.equal(await page.textContent('#account'),'Test account');
  let navigations = 0;
  page.on('framenavigated',()=>navigations++);
  await send('after reopen');
  await page.waitForSelector('article:has-text("after reopen")');
  await stop();
  await page.waitForSelector('#connection:has-text("Reconnecting")');
  await start();
  await send('during reconnect');
  await connected();
  await page.waitForSelector('article:has-text("during reconnect")');
  await browser.setOffline(true);
  await page.evaluate(()=>window.dispatchEvent(new Event('pagehide')));
  await send('while offline');
  await browser.setOffline(false);
  await page.evaluate(()=>window.dispatchEvent(new PageTransitionEvent('pageshow',{persisted:true})));
  await connected();
  await page.waitForSelector('article:has-text("while offline")');
  await send('after resume');
  await page.waitForSelector('article:has-text("after resume")');
  assert.equal(await page.locator('article').count(),6);
  assert.equal(navigations,0);
  await page.locator('article:has-text("after resume") .moveToTrash').click();
  await page.locator('article:has-text("after resume")').waitFor({state:'detached'});
  await page.click('#trash');
  await page.click('#restoreAll');
  await page.click('#accept');
  await page.waitForSelector('#greeting:has-text("Trash is empty")');
  await page.click('#all');
  await page.waitForSelector('article:has-text("after resume")');
  await page.click('#preferences');
  await page.click('[data-panel=hooksPage]');
  await page.click('#newHook');
  await page.fill('#hookForm [name=name]','Backup robot');
  await page.selectOption('#hookForm [name=appid]',String(app.id));
  await page.click('#saveHook');
  await page.waitForSelector('.hookItem:has-text("Backup robot")');
  await page.evaluate(() => Object.defineProperty(navigator,'clipboard',{value:{writeText:t=>window.copied=t}}));
  await page.click('.hookItem button:has-text("Copy URL")');
  await page.waitForFunction(()=>window.copied);
  const url = await page.evaluate(()=>window.copied);
  assert(url.startsWith(base+'/api/webhooks/'));
  await page.click('.hookItem button:has-text("Edit")');
  await page.fill('#hookName','Backup monitor');
  await page.fill('#hookAvatar',base+'/api/profile/avatar');
  await page.click('#saveHook');
  await page.waitForSelector('.hookItem:has-text("Backup monitor") img');
  assert.equal(await page.textContent('.hookName small'),'#general');
  await page.keyboard.press('Escape');
  const posted = await fetch(url+'?wait=true',{method:'POST',headers:{'Content-Type':'application/json'},
    body:JSON.stringify({embeds:[{title:'Webhook report',description:'__Underlined__ ||secret|| <t:1700000000:R> `<b>`',color:0}]})});
  assert(posted.ok);
  const endpoint = url+'/messages/'+(await posted.json()).id;
  await page.waitForSelector('#messages .embedCard:has-text("Webhook report")');
  await page.waitForSelector('article:has-text("Backup monitor") .hookBadge');
  assert.equal(await page.locator('.embedCard u').textContent(),'Underlined');
  await page.click('.embedCard .spoiler');
  await page.waitForSelector('.embedCard:has-text("secret")');
  assert.equal(await page.locator('.embedCard time').count(),1);
  await fetch(endpoint,{method:'PATCH',headers:{'Content-Type':'application/json'},body:'{"content":"Updated report"}'});
  await page.waitForSelector('article:has-text("Updated report")');
  assert.equal((await fetch(endpoint,{method:'DELETE'})).status,204);
  await page.waitForSelector('article:has-text("Updated report")',{state:'detached'});
  await page.click('.channelName:has-text("general")');
  await page.click('#embed');
  await page.click('#sendEmbed');
  await page.waitForSelector('#editorError:has-text("empty embed")');
  await page.fill('#embedList [name=title]','Daily backup');
  await page.fill('#embedList [name=description]','**Complete** · all volumes saved.');
  await page.click('#embedList summary:has-text("Fields")');
  await page.click('#embedList button:has-text("Add field")');
  await page.fill('.embedField [name=name]','Size');
  await page.fill('.embedField [name=value]','1.2 GB');
  await page.check('.embedField [name=inline]');
  await page.waitForSelector('#embedPreview .inline:has-text("1.2 GB")');
  await page.setInputFiles('#embedFiles',{name:'photo.png',mimeType:'image/png',buffer:image});
  await page.click('#embedList summary:has-text("Images")');
  await page.fill('#embedList [name="image.url"]','attachment://photo.png');
  await page.waitForSelector('#embedPreview .embedImage img');
  await page.click('#addEmbed');
  await page.locator('#embedList [name=title]').last().fill('Next backup');
  await page.locator('[aria-label="Move embed up"]').last().click();
  assert.equal(await page.locator('#embedPreview .embedTitle').first().textContent(),'Next backup');
  await page.locator('#embedList button:has-text("Remove embed")').first().click();
  await page.click('#copyPayload');
  assert.equal(JSON.parse(await page.evaluate(()=>window.copied)).embeds[0].fields[0].inline,true);
  await page.setViewportSize({width:375,height:690});
  assert(await page.locator('.studio').evaluate(el=>el.scrollWidth<=el.clientWidth));
  await page.click('#applyEmbed');
  await page.click('#previews button:has-text("1 embed")');
  await page.click('#sendEmbed');
  await page.waitForSelector('#messages article:has-text("Daily backup") .embedImage img');
  await page.waitForFunction(()=>document.querySelector('#messages .embedImage img')?.naturalWidth>0);
  assert.equal(await page.locator('article:has-text("Daily backup") .gallery').count(),0);
  await page.setViewportSize({width:1280,height:820});
  await page.click('#preferences');
  await page.click('#logout');
  await page.waitForSelector('#authTitle:has-text("Welcome back")');
  await page.fill('#username','tester');
  await page.fill('#password','test-password-123');
  await page.click('#signIn');
  await connected();
  assert.deepEqual(errors,[]);
  console.log('Channels, webhooks, embed editor, Trash, profile, restart, offline resume and sign-in checks passed.');
}

test().finally(async () => {
  hook.close();
  await browser?.close();
  if (server && !server.killed && server.exitCode === null) await stop();
  fs.rmSync(folder,{recursive:true,force:true});
});
