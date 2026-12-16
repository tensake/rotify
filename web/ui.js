import {format,renderEmbeds,webURL} from '/embeds.js';

const $ = id => document.getElementById(id);
const node = (tag, cls, text) => {
  const el = document.createElement(tag);
  if (cls) el.className = cls;
  if (text != null) el.textContent = text;
  return el;
};
function icon(name) {
  const svg = document.createElementNS('http://www.w3.org/2000/svg', 'svg');
  const use = document.createElementNS(svg.namespaceURI, 'use');
  use.setAttribute('href', '#' + name);
  svg.append(use);
  return svg;
}
let channels = [], groups = [];
const hashView = () => location.hash === '#trash' ? 'trash' : Number(location.hash.slice(1)) || 0;
let selected = /^#(settings|embed)\//.test(location.hash)
  ? history.state?.from ?? (Number(location.hash.split('/')[1]) || 0)
  : hashView();
let cursor = '', revision = 0, latest = 0, previousDay = '', noticeTimer, searchTimer, refreshTimer;
const drafts = new Map();
let files = [], options = {};
const channel = id => channels.find(c => c.id === id);
const current = () => channel(selected);
const feed = $('feed'), text = $('text'), form = $('details');
const bottom = () => feed.scrollHeight - feed.scrollTop - feed.clientHeight < 45;
const command = app => `curl "${location.origin}/message" \\\n  -H "X-Gotify-Key: ${app.token}" \\\n  -F "message=Hello from Rotify!"`;

function notify(message) {
  clearTimeout(noticeTimer);
  $('notice').textContent = message;
  noticeTimer = setTimeout(() => $('notice').textContent = '', 3500);
}
function report(e) {
  if (!$('editor').hidden) $('editorError').textContent = e.message;
  else if ($('groupDialog').open) $('groupProblem').textContent = e.message;
  else if (!$('channelPage').hidden) channelStatus(e.message,true);
  else if ($('preferencesPage').open) settingsStatus(e.message,true);
  else notify(e.message);
}
function confirmAction(title,message,label) {
  const dialog = $('confirmation');
  $('question').textContent = title;
  $('consequence').textContent = message;
  $('accept').textContent = label;
  dialog.returnValue = '';
  dialog.showModal();
  return new Promise(resolve => dialog.onclose = () => resolve(dialog.returnValue === 'yes'));
}
let confirmationPending;
function confirmPassword() {
  if (confirmationPending) return confirmationPending;
  const dialog = $('reauth'), form = $('confirmPassword');
  $('reauthUser').value = account.name;
  $('reauthError').textContent = '';
  dialog.returnValue = '';
  $('reauthCancel').onclick = () => dialog.close();
  form.onsubmit = async event => {
    event.preventDefault();
    const submit = form.querySelector('.primary');
    submit.disabled = true;
    try {
      await api('/auth/reauth','POST',{password:$('reauthPass').value});
      if (dialog.open) dialog.close('confirmed');
    } catch(e) {
      $('reauthError').textContent = e.message;
      $('reauthPass').select();
    } finally { submit.disabled = false; }
  };
  dialog.showModal();
  confirmationPending = new Promise(resolve => {
    dialog.onclose = () => {
      form.reset();
      confirmationPending = null;
      resolve(dialog.returnValue === 'confirmed');
    };
  });
  return confirmationPending;
}
async function api(path, method = 'GET', body, retry = true) {
  const file = body instanceof FormData;
  const response = await fetch(path, {
    method,
    headers: body && !file ? {'Content-Type':'application/json','X-Rotify':'web'} : {'X-Rotify':'web'},
    signal: AbortSignal.timeout?.(file ? 120000 : 20000),
    body: file ? body : JSON.stringify(body)
  });
  const data = await response.text();
  if (!response.ok) {
    if (response.status === 401 && account) signedOut();
    let reason = data;
    try { reason = JSON.parse(data).errorDescription; } catch {}
    if (retry && response.status === 403 && reason === 'Confirm your password' &&
        await confirmPassword()) return api(path,method,body,false);
    throw Object.assign(new Error(reason || response.statusText),{status:response.status});
  }
  return data ? JSON.parse(data) : null;
}
function sidebar(open) {
  $('sidebar').classList.toggle('open', open);
  $('menu').setAttribute('aria-expanded', String(open));
  $('workspace').inert = open || !$('channelPage').hidden || !$('editor').hidden;
  if (open) $('closeNav').focus();
  else if (matchMedia('(max-width:760px)').matches) $('menu').focus();
}
$('menu').onclick = () => sidebar(true);
$('closeNav').onclick = () => sidebar(false);
document.addEventListener('keydown', e => {
  if (e.key !== 'Escape' || document.querySelector('dialog[open]')) return;
  if (drag) finishDrag(false);
  else if (!$('editor').hidden) closeEditor();
  else if (!$('channelPage').hidden) closeChannel();
  else if ($('sidebar').classList.contains('open')) sidebar(false);
});
document.addEventListener('pointerdown', e => {
  if ($('sidebar').classList.contains('open') && !$('sidebar').contains(e.target) && !e.target.closest('dialog')) sidebar(false);
});
matchMedia('(max-width:760px)').addEventListener('change', () => sidebar(false));
function avatar(app, small = false) {
  if (app?.image) {
    const img = node('img', small ? '' : 'avatar');
    img.src = '/' + app.image;
    img.alt = '';
    return img;
  }
  return small ? icon('hash') : node('span', 'avatar', app?.name.slice(0,1).toUpperCase() || '#');
}
function tool(symbol,title,click) {
  const b = node('button','icon');
  b.setAttribute('aria-label',b.title = title);
  b.append(icon(symbol));
  b.onclick = click;
  return b;
}
function channelList() {
  if (drag) return;
  const list = document.createDocumentFragment();
  const focused = document.activeElement.closest('.channel')?.dataset.id;
  const byGroup = new Map();
  for (const c of channels) {
    if (!byGroup.has(c.groupId)) byGroup.set(c.groupId,[]);
    byGroup.get(c.groupId).push(c);
  }
  for (const g of [{id:0}, ...groups]) {
    if (g.id) {
      const heading = node('div','heading');
      heading.dataset.group = g.id;
      const controls = node('div','groupControls');
      controls.append(tool('gear',`Edit ${g.name}`,() => groupDialog(g)),
        tool('plus',`Create channel in ${g.name}`,() => openChannel(null,g.id)));
      heading.append(node('span','ellipsis',g.name),controls);
      list.append(heading);
    }
    const items = byGroup.get(g.id) || [];
    if (!items.length && groups.length) {
      const empty = node('div','groupEmpty','Drop channels here');
      empty.dataset.group = g.id;
      list.append(empty);
    }
    for (const c of items) {
      const row = node('div','channel');
      row.dataset.id = c.id;
      row.dataset.group = g.id;
      const b = node('button','channelName');
      b.append(avatar(c,true), node('span','ellipsis',c.name));
      b.title = `${c.name} · Drag or use Alt + ↑/↓ to move`;
      b.setAttribute('aria-keyshortcuts','Alt+ArrowUp Alt+ArrowDown');
      if (c.unread) b.append(node('span','count',c.unread));
      if (c.id === selected) b.setAttribute('aria-current','page');
      b.onclick = () => choose(c.id);
      b.onpointerdown = e => startDrag(e,c,row);
      b.ondragstart = () => false;
      b.onkeydown = e => {
        if (!e.altKey || !['ArrowUp','ArrowDown'].includes(e.key)) return;
        e.preventDefault();
        const at = items.indexOf(c), up = e.key === 'ArrowUp';
        if (up ? at>0 : at<items.length-1) move(c.id,g.id,items[up ? at-1 : at+2]?.id);
      };
      row.append(b,tool('gear',`Settings for ${c.name}`,() => openChannel(c)));
      list.append(row);
    }
  }
  $('channels').replaceChildren(list);
  if (focused) $('channels').querySelector(`[data-id="${focused}"] .channelName`)?.focus({preventScroll:true});
}
async function move(id,groupId,before) {
  try {
    await api(`/api/channels/${id}/move`,'PUT',{groupId,before});
    await syncChannels();
  } catch(e) {report(e);}
}
let drag;
function startDrag(e,c,row) {
  if (drag || !e.isPrimary || e.button !== 0) return;
  const b = e.currentTarget;
  b.setPointerCapture(e.pointerId);
  drag = {id:c.id,b,x:e.clientX,y:e.clientY,pointer:e.pointerId};
  b.onpointermove = event => {
    if (!drag || event.pointerId !== drag.pointer) return;
    const {clientX:x,clientY:y} = event;
    if (!drag.ghost) {
      if (Math.hypot(x-drag.x,y-drag.y)<6) return;
      drag.ghost = node('div','ghost ellipsis',c.name);
      document.body.append(drag.ghost);
      row.classList.add('dragging');
    }
    drag.ghost.style.left = `${x+12}px`;
    drag.ghost.style.top = `${y+6}px`;
    const nav = $('channels').parentElement, bounds = nav.getBoundingClientRect();
    if (y<bounds.top+30 || y>bounds.bottom-30) nav.scrollBy(0,y<bounds.top+30?-16:16);
    drag.target?.classList.remove('dropBefore','dropAfter');
    const target = document.elementFromPoint(x,y)?.closest('[data-group]');
    drag.target = target === row ? null : target;
    if (!drag.target) return;
    const box = target.getBoundingClientRect();
    const after = !target.dataset.id || y>box.top+box.height/2;
    target.classList.add(after?'dropAfter':'dropBefore');
    drag.group = Number(target.dataset.group);
    const items = channels.filter(item => item.groupId===drag.group && item.id!==c.id);
    const index = items.findIndex(item => item.id===Number(target.dataset.id));
    drag.before = items[index+Number(after)]?.id;
  };
  b.onpointerup = () => finishDrag(true);
  b.onlostpointercapture = () => finishDrag(false);
}
function finishDrag(drop) {
  const d = drag;
  if (!d) return;
  drag = null;
  d.b.onpointermove = d.b.onpointerup = d.b.onlostpointercapture = null;
  if (d.b.hasPointerCapture(d.pointer)) d.b.releasePointerCapture(d.pointer);
  if (!d.ghost) return;
  d.ghost.remove();
  d.target?.classList.remove('dropBefore','dropAfter');
  channelList();
  if (drop && d.target) move(d.id,d.group,d.before);
}
function navigation() {
  const active = current(), trash = selected === 'trash';
  $('all').setAttribute('aria-current', selected === 0 ? 'page' : 'false');
  $('trash').setAttribute('aria-current', trash ? 'page' : 'false');
  channelList();
  $('headIcon').setAttribute('href', trash ? '#bin' : active ? '#hash' : '#inbox');
  $('title').textContent = trash ? 'Trash' : active?.name || 'All messages';
  $('description').textContent = trash ? 'Restore deleted messages to their original channels.' : active?.description || '';
  document.title = `${$('editor').hidden ? $('title').textContent : 'Embed editor'} · Rotify`;
  $('settings').hidden = !active;
  $('composerDock').inert = !active;
  composerSpace();
  text.placeholder = `Message #${active?.name}`;
}
let channelRequest = 0, groupRequest = 0, initialRoute = true;
async function syncChannels(withGroups=false) {
  const request = ++channelRequest;
  if (withGroups) groupRequest = request;
  const [list,categories] = await Promise.all([api('/api/channels'),withGroups ? api('/api/groups') : null]);
  if (categories && groupRequest === request) groups = categories;
  else if (request !== channelRequest) return;
  if (request === channelRequest) channels = list;
  else if (initialRoute) return;
  for (const id of drafts.keys()) if (!channel(id)) drafts.delete(id);
  if (selected !== 'trash' && !current() && (selected || !location.hash)) {
    closeEditor();
    selected = channels[0]?.id || 0;
  }
  if (!$('channelPage').hidden) {
    if (editing && !channel(editing.id)) closeChannel();
    else {
      if (editing) {
        $('token').value = channel(editing.id).token;
        listenerDetails(channel(editing.id).listenerToken);
      }
      if (categories) groupOptions(Number($('category').value));
    }
  }
  navigation();
  if (initialRoute) {
    initialRoute = false;
    if (/^#(settings|embed)\//.test(location.hash)) route();
  }
}
let destination = null;
function choose(id) {
  closeEditor();
  sidebar(false);
  clearTimeout(searchTimer);
  clearTimeout(readTimer);
  destination = id;
  load().catch(report);
}
// Commit the selected channel, its draft and its history in the same frame.
// The old feed stays in place while the request is in flight.
function switchChannel(id) {
  if (current()) drafts.set(selected,{text:text.value, files, options});
  destination = null;
  selected = id;
  history.replaceState(null, '', '#' + id);
  const draft = drafts.get(id);
  text.value = draft?.text || '';
  files = draft?.files || [];
  options = draft?.options || {};
  previews();
  resize();
  $('search').value = '';
  navigation();
}
$('home').onclick = $('all').onclick = () => choose(0);
$('trash').onclick = () => choose('trash');
$('restoreAll').onclick = async () => {
  if (!await confirmAction('Restore all messages?','Return every message in Trash to its original channel, including messages outside the current page.','Restore all')) return;
  try {
    await api('/api/trash/restore','POST');
    await refresh();
  } catch (e) {report(e);}
};

function welcome() {
  const app = current(), search = $('search').value.trim();
  const trash = selected === 'trash';
  $('restoreAll').hidden = !trash || !latest || !!search;
  $('welcome').hidden = !!latest;
  $('first').hidden = trash || !!channels.length || !!search;
  $('example').hidden = !app || !!search;
  $('startIcon').setAttribute('href', trash ? '#bin' : app ? '#hash' : '#inbox');
  $('greeting').textContent = search ? 'No results' : trash ? 'Trash is empty' : app ? `Welcome to #${app.name}!` : 'All messages';
  $('intro').textContent = search ? 'Try another search.' : trash ? 'Deleted messages will appear here until you restore them.' : app ? 'Send a message below or post one from your terminal.' :
    channels.length ? 'Messages from all your channels will appear here.' : 'Create your first channel to start receiving notifications.';
  $('command').textContent = app ? command(app) : '';
}
function showImage(src,alt) {
  const img = $('viewer').querySelector('img');
  img.alt = alt;
  img.src = src;
  $('viewer').showModal();
}
$('viewer').onclick = () => $('viewer').close();
$('viewer').onclose = () => $('viewer').querySelector('img').removeAttribute('src');

function extras(content,m,previewFiles) {
  const data = m.extras || {};
  const used = renderEmbeds(content,data['rotify::embeds'],data['rotify::files'],showImage);
  const fields = data['rotify::fields'];
  if (Array.isArray(fields) && fields.length) {
    const list = node('dl','fields');
    for (const f of fields) {
      const item = node('div');
      item.append(node('dt','',f?.name),node('dd','',f?.value));
      list.append(item);
    }
    content.append(list);
  }
  const images = data['rotify::images'];
  const urls = previewFiles ? previewFiles.map(f=>f.url).filter(url=>!used.has(url)) :
    Array.isArray(images) ? images.filter(s => typeof s === 'string' && !used.has(s) && /^\/attachments\/[a-f0-9]+\.\w+$/.test(s)) : [];
  const remote = data['client::notification']?.bigImageUrl;
  if (webURL(remote) && ![...used,...urls].some(path => remote.endsWith(path))) urls.push(remote);
  if (urls.length) {
    const gallery = node('div','gallery');
    for (const url of urls) {
      const button = node('button');
      button.type = 'button';
      const img = node('img','picture');
      img.alt = m.title || 'Attached image';
      img.referrerPolicy = 'no-referrer';
      img.loading = 'lazy';
      img.src = url;
      button.append(img);
      button.onclick = () => showImage(url,img.alt);
      gallery.append(button);
    }
    content.append(gallery);
  }
  const choices = data['rotify::actions']?.buttons;
  if (!Array.isArray(choices)) return;
  content.append(responseRow(m.id,data['rotify::response'],m.trashedAt ? [] : choices));
}
function responseRow(id,response,choices = [response]) {
  const row = node('div','buttons responses');
  if (response) {
    const state = {sending:'Sending…',recorded:'Recorded',delivered:'Delivered',failed:'Delivery failed'};
    const label = node('span','answer',`${response.label} · ${state[response.status]}`);
    label.title = new Date(response.at).toLocaleString();
    row.append(label);
  }
  for (const b of choices) {
    if (response && (response.status !== 'failed' || response.value !== b.value)) continue;
    const button = node('button','',response ? 'Retry' : b.label);
    button.type = 'button';
    button.disabled = id == null;
    button.onclick = async () => {
      for (const other of row.querySelectorAll('button')) other.disabled = true;
      try {
        const result = await api(`/api/messages/${id}/respond`,'POST',{value:b.value,retry:!!response});
        row.replaceWith(responseRow(id,result));
      } catch (e) {
        report(e);
        for (const other of row.querySelectorAll('button')) other.disabled = false;
      }
    };
    row.append(button);
  }
  return row;
}
function render(m,previewFiles) {
  const app = channel(m.appid);
  const article = node('article'), content = node('div','content');
  if (!previewFiles) article.dataset.id = m.id;
  article.dataset.dismissed = !!m.dismissed;
  if (m.trashedAt) article.dataset.trashed = m.trashedAt;
  const date = new Date(m.date);
  const time = node('time','',date.toLocaleTimeString([], {hour:'2-digit',minute:'2-digit'}));
  time.dateTime = m.date;
  time.title = date.toLocaleString();
  const source = m.extras?.['rotify::sender'];
  const sender = typeof source?.username === 'string' ? source : null;
  const name = app?.name || `#${m.appid}`;
  content.append(node('strong','',sender?.username || name));
  if (sender) content.append(node('span','hookBadge','Webhook'),node('span','state',`#${name}`));
  content.append(time);
  if (m.trashedAt) content.append(node('span','state',`Deleted ${new Date(m.trashedAt).toLocaleString()}`));
  if (m.dismissed) content.append(node('span','state','Dismissed'));
  else if (m.priority > 4) content.append(node('span','state',`Priority ${m.priority}`));
  if (m.title) content.append(node('div','subject',m.title));
  if (!m.extras?.['rotify::fallback']) {
    const body = node('div','body');
    if (m.extras?.['client::display']?.contentType === 'text/markdown') format(body,m.message,!!sender || !!m.extras['rotify::embeds']);
    else body.textContent = m.message;
    content.append(body);
  }
  extras(content,m,previewFiles);
  article.append(sender ? hookAvatar(sender.username,sender.avatar_url) : avatar(app),content);
  if (previewFiles) return article;
  const buttons = m.extras?.['client::action']?.buttons;
  if (!m.trashedAt && Array.isArray(buttons)) {
    const actions = node('div','buttons');
    for (const b of buttons) {
      const request = b?.http;
      if (typeof b?.label !== 'string' || typeof request?.url !== 'string' ||
          !/^https?:\/\//i.test(request.url) || !request.method) continue;
      const button = node('button','',b.label);
      button.title = `${request.method} ${request.url}`;
      button.onclick = async () => {
        if (!await confirmAction(`${b.label}?`,button.title,'Continue')) return;
        button.disabled = true;
        try {
          const response = await fetch(request.url, {
            method:request.method, headers:request.headers, body:request.body,
            credentials:'omit', referrerPolicy:'no-referrer', signal:AbortSignal.timeout(15000)
          });
          await response.body?.cancel();
          if (!response.ok) throw new Error(`Action failed: HTTP ${response.status}`);
          button.textContent = `${b.label} ✓`;
        } catch (e) { report(e); }
        finally { button.disabled = false; }
      };
      actions.append(button);
    }
    content.append(actions);
  }
  const controls = node('div','messageActions');
  function action(symbol,label,path,method='POST') {
    const button = tool(symbol,label,async () => {
      for (const b of controls.children) b.disabled = true;
      try {
        await api(path,method);
        await refresh();
      } catch (e) {
        for (const b of controls.children) b.disabled = false;
        report(e);
      }
    });
    controls.append(button);
    return button;
  }
  if (m.trashedAt) {
    action('restore','Restore message',`/api/trash/${m.id}/restore`);
  } else {
    if (m.dismissed) action('restore','Restore to inbox',`/api/messages/${m.id}/restore`);
    else action('check','Dismiss and keep in history',`/api/messages/${m.id}/dismiss`);
    action('bin','Move to Trash',`/message/${m.id}`,'DELETE').classList.add('moveToTrash');
  }
  article.append(controls);
  return article;
}
function append(m,existing) {
  if (m.id <= latest) return;
  const date = new Date(m.date);
  const day = date.toLocaleDateString([], {month:'long',day:'numeric',year:'numeric'});
  if (day !== previousDay) $('messages').append(node('div','date',day));
  previousDay = day;
  $('messages').append(existing || render(m));
  latest = m.id;
  $('welcome').hidden = true;
}
let readTimer;
function markRead() {
  const app = current();
  if (!account || !app || !latest || destination !== null || $('search').value || document.hidden || !$('channelPage').hidden || !$('editor').hidden || $('preferencesPage').open || !bottom() || latest <= app.lastRead) return;
  clearTimeout(readTimer);
  const id = latest;
  readTimer = setTimeout(() => api(`/api/channels/${app.id}/read`, 'POST', {id}).catch(report), 120);
}
feed.onscroll = () => { $('jump').hidden = bottom(); markRead(); };
function composerSpace() {
  const dock = $('composerDock');
  feed.parentElement.style.setProperty('--space',`${dock.inert ? 0 : dock.offsetHeight}px`);
}
const follow = new ResizeObserver(() => {
  composerSpace();
  if ($('jump').hidden) feed.scrollTop = feed.scrollHeight;
});
follow.observe($('messages'));
follow.observe($('composerDock'),{box:'border-box'});
document.addEventListener('visibilitychange', markRead);
$('jump').onclick = () => { feed.scrollTop = feed.scrollHeight; markRead(); };
const motion = matchMedia('(prefers-reduced-motion: no-preference)');
const rowKey = row => row.dataset.id || row.textContent;
function positions() {
  const before = new Map();
  const bounds = feed.getBoundingClientRect();
  for (const row of $('messages').children) {
    const box = row.getBoundingClientRect();
    if (box.bottom > bounds.top && box.top < bounds.bottom) before.set(rowKey(row),box.top);
  }
  return before;
}
function animateRows(before) {
  const bounds = feed.getBoundingClientRect();
  const moves = [];
  for (const row of $('messages').children) {
    const box = row.getBoundingClientRect();
    const top = before.get(rowKey(row));
    if (top === undefined && (box.bottom <= bounds.top || box.top >= bounds.bottom)) continue;
    if (top === box.top) continue;
    const start = top === undefined ? {opacity:0,translate:'0 8px'} : {translate:`0 ${top-box.top}px`};
    moves.push([row,start]);
  }
  for (const [row,start] of moves) {
    row.animate([start,{translate:'0 0',opacity:1}],{duration:200,easing:'cubic-bezier(.2,.75,.25,1)'});
  }
}
let incoming;
async function load(older = false, keepPosition = false) {
  if (older && destination !== null) return;
  const n = ++revision;
  const target = destination ?? selected;
  const switching = destination !== null;
  const params = new URLSearchParams({limit:50});
  if (target && target !== 'trash') params.set('appid',target);
  const search = switching ? '' : $('search').value.trim();
  if (search) params.set('q',search);
  const path = target === 'trash' ? '/api/trash' : target || search ? '/api/history' : '/message';
  // A socket event may arrive between the database snapshot and the HTTP
  // response. Replay it after replacing the timeline, deduplicated by id.
  const pending = incoming = older ? null : {target, messages:[], responses:new Map()};
  let page;
  try { page = await api(older ? cursor : `${path}?${params}`); }
  catch (e) {
    if (n !== revision) return;
    destination = null;
    throw e;
  }
  finally { if (incoming === pending) incoming = null; }
  if (n !== revision) return;
  const height = feed.scrollHeight, top = feed.scrollTop;
  const before = switching && motion.matches ? positions() : null;
  if (switching) switchChannel(target);
  const rows = page.messages.reverse();
  if (!older) {
    // Reuse shared rows (especially decoded images) when moving between
    // the combined inbox and one channel. Refreshes still reconcile edits.
    const shared = new Map();
    if (switching) {
      for (const row of $('messages').querySelectorAll('article')) {
        for (const animation of row.getAnimations()) animation.cancel();
        shared.set(Number(row.dataset.id),row);
      }
    }
    latest = 0;
    previousDay = '';
    $('messages').replaceChildren();
    for (const m of rows.concat(pending.messages)) {
      const response = pending.responses.get(m.id);
      if (response) m.extras['rotify::response'] = response;
      const row = shared.get(m.id);
      const reuse = row && row.dataset.trashed === m.trashedAt && row.dataset.dismissed === String(!!m.dismissed) && !m.extras?.['rotify::actions'] && !m.extras?.['rotify::sender'];
      append(m,reuse ? row : null);
    }
  } else {
    const fragment = document.createDocumentFragment();
    let day;
    for (const m of rows) {
      const d = new Date(m.date).toLocaleDateString([], {month:'long',day:'numeric',year:'numeric'});
      if (d !== day) fragment.append(node('div','date',d));
      day = d;
      fragment.append(render(m));
    }
    if ($('messages').firstChild?.textContent === day) $('messages').firstChild.remove();
    $('messages').prepend(fragment);
  }
  cursor = page.paging.next;
  $('older').hidden = !cursor;
  welcome();
  feed.scrollTop = older ? top + feed.scrollHeight - height : keepPosition && !switching ? top : feed.scrollHeight;
  $('jump').hidden = bottom();
  if (before) animateRows(before);
  markRead();
}
async function refresh() {
  const keep = !bottom();
  await syncChannels(true);
  await load(false,keep);
}
$('older').onclick = () => load(true).catch(report);
$('search').oninput = () => {
  if (destination !== null) {destination = null; revision++;}
  clearTimeout(searchTimer);
  searchTimer = setTimeout(() => load().catch(report),180);
};
function resize() {
  text.style.height = 'auto';
  text.style.height = Math.min(160,Math.max(34,text.scrollHeight)) + 'px';
}
function previews() {
  const box = $('previews');
  for (const img of box.querySelectorAll('img')) URL.revokeObjectURL(img.src);
  box.replaceChildren();
  const embeds = options.extras?.['rotify::embeds'];
  if (embeds?.length) {
    const edit = node('button','ellipsis',`${embeds.length} embed${embeds.length===1?'':'s'}`);
    edit.type = 'button';
    edit.onclick = () => $('embed').click();
    box.append(edit);
  }
  for (const [index,file] of files.entries()) {
    const img = node('img');
    img.alt = file.name;
    img.src = URL.createObjectURL(file);
    const remove = node('button');
    remove.type = 'button';
    remove.title = `Remove ${file.name}`;
    remove.setAttribute('aria-label',remove.title);
    remove.append(img,icon('close'));
    remove.onclick = () => {
      if (text.readOnly) return;
      files.splice(index,1);
      previews();
    };
    box.append(remove);
  }
  const tags = [options.title, options.priority != null ? `Priority ${options.priority}` : '',
    options.fields && `${options.fields.length} fields`, options.actions && `${options.actions.buttons.length} buttons`];
  if (tags.some(Boolean)) {
    const edit = node('button','ellipsis',tags.filter(Boolean).join(' · '));
    edit.type = 'button';
    edit.onclick = () => $('rich').click();
    box.append(edit);
  }
  box.hidden = !box.childElementCount;
}
function attach(list) {
  if (!current() || text.readOnly || !list.length) return;
  const next = files.concat([...list]);
  if (next.some(f => !/^image\/(png|jpeg|webp|gif)$/.test(f.type))) return notify('Use PNG, JPEG, WebP or GIF.');
  if (next.length > 4 || next.reduce((n,f) => n+f.size,0)>8*1024*1024) return notify('Up to 4 images, 8 MiB total.');
  files = next;
  previews();
  text.focus();
}
$('attach').onclick = () => $('images').click();
$('images').onchange = () => { attach($('images').files); $('images').value = ''; };
text.onpaste = e => {
  if (e.clipboardData.files.length) { e.preventDefault(); attach(e.clipboardData.files); }
};
document.ondragover = e => { if (e.dataTransfer.types.includes('Files')) e.preventDefault(); };
document.ondrop = e => {
  if (!e.dataTransfer.files.length) return;
  e.preventDefault();
  if ($('channelPage').hidden && $('editor').hidden && !document.querySelector('dialog[open]')) attach(e.dataTransfer.files);
};
function pair(id,data = {}) {
  const holder = $(id), field = id === 'fields';
  if (holder.childElementCount >= (field ? 24 : 8)) return;
  const row = node('div','row pair');
  for (const key of [field ? 'name' : 'label','value']) {
    const input = node('input');
    input.required = true;
    input.placeholder = key === 'value' ? 'Value' : field ? 'Field name' : 'Button label';
    input.setAttribute('aria-label',input.placeholder);
    input.maxLength = field ? 256 : 64;
    input.value = data[key] || '';
    input.oninput = () => input.setCustomValidity('');
    row.append(input);
  }
  const remove = node('button','icon');
  remove.type = 'button';
  remove.setAttribute('aria-label','Remove row');
  remove.append(icon('close'));
  remove.onclick = () => row.remove();
  row.append(remove);
  holder.append(row);
  return row.firstChild;
}
$('addField').onclick = () => pair('fields')?.focus();
$('addButton').onclick = () => pair('buttons')?.focus();
$('rich').onclick = async () => {
  if (text.readOnly) return;
  $('subject').value = options.title || '';
  $('priority').value = options.priority ?? '';
  $('fields').replaceChildren();
  $('buttons').replaceChildren();
  options.fields?.forEach(f => pair('fields',f));
  options.actions?.buttons.forEach(b => pair('buttons',b));
  try {
    const names = await api('/api/webhooks');
    $('hook').replaceChildren(new Option('Save in Rotify',''),...names.map(n => new Option(n,n)));
    $('hook').value = options.actions?.webhook || '';
    $('hookHint').hidden = !!names.length;
    $('options').showModal();
  } catch (e) {report(e);}
};
$('resetOptions').onclick = () => { options = options.extras ? {extras:options.extras} : {}; previews(); $('options').close(); };
$('customize').onsubmit = e => {
  e.preventDefault();
  const data = options.extras ? {extras:options.extras} : {};
  if ($('subject').value.trim()) data.title = $('subject').value.trim();
  if ($('priority').value) data.priority = $('priority').valueAsNumber;
  for (const id of ['fields','buttons']) {
    const rows = [];
    for (const row of $(id).children) {
      const [label,input] = row.children, value = input.value.trim();
      if (!label.value.trim() || !value || (id === 'buttons' && rows.some(b => b.value === value))) {
        input.setCustomValidity('Enter nonempty fields and unique button values.');
        input.reportValidity();
        input.setCustomValidity('');
        return;
      }
      rows.push({[id === 'fields' ? 'name' : 'label']:label.value.trim(),value});
    }
    if (!rows.length) continue;
    if (id === 'fields') data.fields = rows;
    else data.actions = {buttons:rows,webhook:$('hook').value || undefined};
  }
  options = data;
  previews();
  $('options').close();
  text.focus();
};
for (const b of document.querySelectorAll('[data-close]')) b.onclick = () => b.closest('dialog').close();
text.oninput = resize;
text.onkeydown = e => {
  if (e.key === 'Enter' && !e.shiftKey && !e.isComposing && e.keyCode !== 229) {
    e.preventDefault();
    $('composer').requestSubmit();
  }
};
$('composer').onsubmit = async e => {
  e.preventDefault();
  const id = selected, message = text.value.trim();
  if (!current() || text.readOnly) return;
  if (!message && !files.length && !options.extras) return notify('Write a message or attach an image.');
  text.readOnly = true;
  try {
    let payload = {appid:id,message,markdown:true,...options};
    if (files.length) {
      const form = new FormData();
      for (const [k,v] of Object.entries(payload)) form.set(k,typeof v === 'object' ? JSON.stringify(v) : v);
      for (const file of files) form.append('image',file);
      payload = form;
    }
    const m = await api('/message','POST',payload);
    closeEditor();
    drafts.delete(id);
    if (id !== selected) return;
    text.value = '';
    files = [];
    options = {};
    previews();
    resize();
    if ($('search').value) { $('search').value = ''; await load(); }
    append(m);
    feed.scrollTop = feed.scrollHeight;
    markRead();
    text.focus();
  } catch (e) { report(e); }
  finally { text.readOnly = false; }
};

let disposeEditor;
async function openEditor(push=true) {
  const app = current();
  if (!app || text.readOnly || !$('editor').hidden) return;
  const {editor} = await import('/editor.js');
  if (app.id !== selected || destination !== null || !account || !$('editor').hidden || !$('channelPage').hidden) return;
  if (push) history.pushState({from:selected},'',`#embed/${selected}`);
  clearTimeout(readTimer);
  $('sidebar').inert = $('workspace').inert = true;
  $('editor').hidden = false;
  document.title = 'Embed editor · Rotify';
  disposeEditor = editor({
    app, node, copy, render, message:text.value, files, options,
    apply(message,embeds,images,send) {
      if (text.readOnly || app.id !== selected) return;
      if (embeds.length) options.extras = {'rotify::embeds':embeds};
      else delete options.extras;
      files = images;
      text.value = message;
      previews();
      resize();
      if (send) $('composer').requestSubmit();
      else closeEditor();
    }
  });
}
function closeEditor() {
  if ($('editor').hidden) return;
  disposeEditor?.();
  disposeEditor = null;
  $('editor').hidden = true;
  $('sidebar').inert = $('workspace').inert = false;
  if (location.hash.startsWith('#embed/')) history.replaceState(null,'','#'+selected);
  document.title = `${$('title').textContent} · Rotify`;
  $('embed').focus();
  markRead();
}
$('embed').onclick = () => openEditor().catch(report);
$('backEditor').onclick = closeEditor;

let editing, editGroup;
function groupDialog(group) {
  editGroup = group;
  $('groupTitle').textContent = group ? 'Edit group' : 'Create group';
  $('groupName').value = group?.name || '';
  $('removeGroup').hidden = !group;
  $('groupProblem').textContent = '';
  $('groupDialog').showModal();
  $('groupName').focus();
}
$('newGroup').onclick = () => groupDialog(null);
$('groupForm').onsubmit = async e => {
  e.preventDefault();
  try {
    await api(editGroup ? `/api/groups/${editGroup.id}` : '/api/groups',editGroup?'PUT':'POST',{name:$('groupName').value});
    $('groupDialog').close();
    await syncChannels(true);
  } catch(e) { report(e); }
};
$('removeGroup').onclick = async () => {
  if (!await confirmAction(`Delete ${editGroup.name}?`,'Channels will move back to Channels. All messages will be kept.','Delete group')) return;
  try {
    await api(`/api/groups/${editGroup.id}`,'DELETE');
    $('groupDialog').close();
    await syncChannels(true);
  } catch(e) {report(e);}
};
function groupOptions(id) {
  $('category').replaceChildren(new Option('Ungrouped','0'),...groups.map(g => new Option(g.name,String(g.id))));
  $('category').value = groups.some(g=>g.id===id) ? id : 0;
}
function channelStatus(message,error=false) {
  $('channelStatus').textContent = message;
  $('channelStatus').classList.toggle('error',error);
}
function openChannel(app,groupId=0,push=true) {
  if (destination !== null) {destination = null; revision++;}
  sidebar(false);
  clearTimeout(readTimer);
  editing = app;
  form.reset();
  if (push) history.pushState({from:selected},'',`#settings/${app?.id || 'new'}`);
  $('channelTitle').textContent = app ? 'Channel settings' : 'Create channel';
  $('channelLabel').textContent = app ? `# ${app.name}` : 'New channel';
  document.querySelector('[data-panel=integration]').hidden = $('delete').hidden = !app;
  $('clearImage').hidden = !app?.image;
  $('save').textContent = app ? 'Save changes' : 'Create channel';
  groupOptions(app?.groupId || groupId);
  listenerDetails(app?.listenerToken);
  if (app) {
    for (const field of ['name','description','defaultPriority']) form.elements[field].value = app[field];
    $('token').value = app.token;
  }
  $('sidebar').inert = $('workspace').inert = true;
  $('channelPage').hidden = false;
  panel('overview');
  (app ? $('closeChannel') : form.elements.name).focus();
}
function closeChannel() {
  if ($('channelPage').hidden) return;
  $('channelPage').hidden = true;
  $('sidebar').inert = $('workspace').inert = false;
  $('token').value = '';
  listenerDetails();
  form.reset();
  editing = null;
  if (location.hash.startsWith('#settings/')) history.replaceState(null,'','#'+selected);
  (current() ? $('settings') : selected === 'trash' ? $('trash') : $('all')).focus();
  markRead();
}
function route() {
  if (location.hash === `#embed/${selected}` && current()) return void openEditor(false).catch(report);
  closeEditor();
  const match = /^#settings\/(new|\d+)$/.exec(location.hash);
  if (match) {
    const app = channel(Number(match[1]));
    if (app || match[1] === 'new') return openChannel(app,0,false);
    history.replaceState(null,'','#'+selected);
  }
  closeChannel();
  const id = hashView();
  if (location.hash && id !== selected && (!id || id === 'trash' || channel(id))) choose(id);
}
window.addEventListener('popstate',() => { if (account) route(); });
$('settings').onclick = () => openChannel(current());
$('first').onclick = $('new').onclick = () => openChannel(null);
$('closeChannel').onclick = closeChannel;
form.onsubmit = async e => {
  e.preventDefault();
  $('save').disabled = true;
  const data = Object.fromEntries(new FormData(form));
  data.defaultPriority = Number(data.defaultPriority);
  data.groupId = Number(data.groupId);
  const creating = !editing;
  try {
    const app = await api(editing ? `/application/${editing.id}` : '/application',editing?'PUT':'POST',data);
    if (creating) {
      editing = app;
      history.replaceState({from:selected},'',`#settings/${app.id}`);
      $('channelTitle').textContent = 'Channel settings';
      $('channelLabel').textContent = `# ${app.name}`;
      document.querySelector('[data-panel=integration]').hidden = $('delete').hidden = false;
      $('token').value = app.token;
      $('save').textContent = 'Save changes';
    }
    if ($('file').files.length) {
      const image = new FormData();
      image.set('file',$('file').files[0]);
      await api(`/application/${app.id}/image`,'POST',image);
    }
    await syncChannels(true);
    if (creating) {closeChannel(); choose(app.id);}
    else {
      editing = channel(app.id);
      $('channelLabel').textContent = `# ${app.name}`;
      $('clearImage').hidden = !editing?.image;
      $('file').value = '';
      channelStatus('Channel saved.');
    }
  } catch (e) { report(e); }
  finally { $('save').disabled = false; }
};
$('clearImage').onclick = async () => {
  try {
    await api(`/application/${editing.id}/image`,'DELETE');
    $('clearImage').hidden = true;
    $('file').value = '';
    channelStatus('Channel icon removed.');
  } catch (e) { report(e); }
};
$('delete').onclick = async () => {
  if (!await confirmAction(`Delete #${editing.name}?`,'This permanently deletes the channel and its entire message history.','Delete channel')) return;
  try {
    const id = editing.id, active = selected === id;
    await api(`/application/${id}`,'DELETE');
    closeChannel();
    await syncChannels(true);
    if (active) choose(channels[0]?.id || 0);
  } catch (e) { report(e); }
};
$('rotate').onclick = async () => {
  if (!await confirmAction('Reset application token?',`Senders using the old token for #${editing.name} will stop working immediately.`,'Reset token')) return;
  $('rotate').disabled = true;
  try {
    const id = editing.id;
    const result = await api(`/application/${id}/security`,'PUT',{regenerateToken:true});
    if (editing?.id !== id) return;
    $('token').value = result.regenerateToken.token;
    if (channel(id)) channel(id).token = $('token').value;
    welcome();
    channelStatus('Old token revoked. Copy your new token above.');
  } catch(e) {report(e);}
  finally { $('rotate').disabled = false; }
};
const streamUrl = new URL('/stream',location.href);
streamUrl.protocol = location.protocol === 'https:' ? 'wss:' : 'ws:';
$('streamUrl').textContent = streamUrl.href;
function listenerDetails(token) {
  $('listenerToken').value = token || '';
  $('listenerDetails').hidden = $('revokeListener').hidden = !token;
  $('setListener').textContent = token ? 'Reset listener token' : 'Create listener token';
}
async function updateListener(remove) {
  const id = editing.id;
  const action = remove ? 'Revoke' : 'Reset';
  if ($('listenerToken').value && !await confirmAction(`${action} listener token?`,
    'Applications using this listener will disconnect immediately. The send token will keep working.',action)) return;
  $('setListener').disabled = $('revokeListener').disabled = true;
  try {
    const data = await api(`/api/channels/${id}/listener`,remove?'DELETE':'PUT');
    if (channel(id)) channel(id).listenerToken = data?.token;
    if (editing?.id === id) {
      listenerDetails(data?.token);
      channelStatus('');
    }
  } catch(e) {report(e);}
  finally { $('setListener').disabled = $('revokeListener').disabled = false; }
}
$('setListener').onclick = () => updateListener(false);
$('revokeListener').onclick = () => updateListener(true);
$('copyListener').onclick = e => copy($('listenerToken').value,e.currentTarget);
$('copyStream').onclick = e => copy(streamUrl.href,e.currentTarget);
async function copy(value, button) {
  try {
    await navigator.clipboard.writeText(value);
    const old = [...button.childNodes];
    button.replaceChildren(icon('check'));
    setTimeout(() => button.replaceChildren(...old),1200);
  } catch {
    $('copyValue').value = value;
    $('manualCopy').showModal();
    $('copyValue').select();
  }
}
$('manualCopy').onclose = () => $('copyValue').value = '';
$('copyToken').onclick = e => copy($('token').value,e.currentTarget);
$('copyCommand').onclick = e => copy(command(current()),e.currentTarget);
$('exampleCopy').onclick = e => copy(command({token:$('token').value}),e.currentTarget);
$('assistantUrl').textContent = location.origin + '/igotify';
$('phoneHint').hidden = location.protocol === 'https:';
$('copyAssistant').onclick = e => copy($('assistantUrl').textContent,e.currentTarget);
$('pairPhone').onsubmit = async e => {
  e.preventDefault();
  const clientToken = $('phoneClient').value;
  const deviceToken = $('phoneKey').value.trim();
  try {
    const result = await api('/igotify/Device','POST',{clientToken,deviceToken,gotifyUrl:location.origin});
    if (!result.Successful) throw new Error('Check the client, SecNtfy token and server address.');
    $('pairPhone').reset();
    $('pairing').open = false;
    await clients();
    settingsStatus('iPhone paired.');
  } catch(e) {report(e);}
};

async function clients() {
  const tokens = await api('/client');
  if (!$('preferencesPage').open || $('devicesPage').hidden) return;
  const phone = $('phoneClient').value;
  $('phoneClient').replaceChildren(new Option('Choose a client',''));
  $('tokens').replaceChildren();
  $('sessions').replaceChildren();
  for (const c of tokens) {
    const row = node('div','row deviceItem');
    const info = node('div','deviceInfo');
    const here = c.id === account.clientId;
    info.append(node('span','',c.name),node('small','',here ? 'This browser' :
      (c.iGotify ? 'iGotify · ' : '')+'Last active ' + new Date(c.lastUsed).toLocaleString()));
    row.append(info);
    if (c.token) {
      $('phoneClient').append(new Option(c.name,c.token,false,c.token===phone));
      const copyButton = node('button','','Copy token');
      copyButton.onclick = () => copy(c.token,copyButton);
      row.append(copyButton);
    }
    const remove = node('button','danger',c.browser ? 'Sign out' : 'Revoke');
    remove.onclick = async () => {
      if (!await confirmAction(`${remove.textContent}: ${c.name}?`,'This device will lose access to Rotify.',remove.textContent)) return;
      try { await api(`/client/${c.id}`,'DELETE'); await clients(); } catch(e) { report(e); }
    };
    if (!here) row.append(remove);
    $(c.browser ? 'sessions' : 'tokens').append(row);
  }
}
let account, setup = false;
function settingsStatus(message, error=false) {
  $('settingsStatus').textContent = message;
  $('settingsStatus').classList.toggle('error',error);
}
function picture(el,name,url) {
  el.textContent = Array.from(name)[0]?.toUpperCase() || '?';
  if (url) {
    const img = node('img');
    img.alt = '';
    img.src = url;
    el.replaceChildren(img);
  }
}
function updateAccount(user) {
  account = user;
  $('account').textContent = user.displayName;
  picture($('me'),user.displayName,user.avatar);
  $('handle').textContent = '@'+user.name;
  $('passwordUser').value = user.name;
  $('displayName').value = user.displayName;
  $('previewName').textContent = user.displayName;
  $('removeAvatar').hidden = !user.avatar;
  picture($('profileAvatar'),user.displayName,user.avatar);
}
function panel(id) {
  const page = $(id).closest('.settings');
  page.querySelector('.settingsBody').scrollTop = 0;
  if (page === $('channelPage')) channelStatus('');
  else settingsStatus('');
  for (const b of page.querySelectorAll('[data-panel]')) {
    $(b.dataset.panel).hidden = b.dataset.panel !== id;
    b.setAttribute('aria-current',b.dataset.panel === id ? 'page' : 'false');
  }
  if (id === 'devicesPage') clients().catch(report);
  if (id === 'hooksPage') hooks().catch(report);
}
for (const b of document.querySelectorAll('[data-panel]')) b.onclick = () => panel(b.dataset.panel);
$('preferences').onclick = () => {
  sidebar(false);
  panel('profilePage');
  updateAccount(account);
  alertState();
  $('preferencesPage').showModal();
};
$('preferencesPage').onclose = () => {
  $('hookList').replaceChildren();
  $('hookForm').hidden = true;
  $('changePassword').reset();
  $('pairPhone').reset();
  $('pairing').open = false;
  $('phoneClient').replaceChildren();
  $('sessions').replaceChildren();
  $('tokens').replaceChildren();
  markRead();
};

const hooksPath = '/api/incoming-webhooks';
function hookAvatar(name,url) {
  const el = node('span','avatar');
  picture(el,name,webURL(url));
  const img = el.querySelector('img');
  if (img) {
    img.loading = 'lazy';
    img.onerror = () => picture(el,name,'');
  }
  return el;
}
function editHook(hook) {
  const editor = $('hookForm');
  editor.dataset.id = hook?.id || '';
  editor.hidden = false;
  $('hookHeading').textContent = hook ? 'Edit webhook' : 'New webhook';
  editor.elements.name.value = hook?.name || '';
  editor.elements.avatar_url.value = hook?.avatar_url || '';
  editor.elements.appid.replaceChildren(...channels.map(c => new Option('#'+c.name,c.id)));
  editor.elements.appid.value = hook?.appid || current()?.id || channels[0]?.id || '';
  editor.elements.name.focus();
}
$('newHook').onclick = () => editHook();
$('cancelHook').onclick = () => { $('hookForm').hidden = true; $('newHook').focus(); };
$('hookForm').onsubmit = async e => {
  e.preventDefault();
  const form = e.currentTarget, id = form.dataset.id;
  const values = Object.fromEntries(new FormData(form));
  values.appid = Number(values.appid);
  $('saveHook').disabled = true;
  try {
    await api(hooksPath+(id ? `/${id}` : ''),id?'PUT':'POST',values);
    form.hidden = true;
    await hooks();
    settingsStatus('Webhook saved.');
  } catch (e) {report(e);}
  finally { $('saveHook').disabled = false; }
};
async function hooks() {
  const hooks = await api(hooksPath);
  const list = $('hookList');
  list.replaceChildren();
  $('newHook').disabled = !channels.length;
  if (!hooks.length) list.append(node('p','',channels.length ? 'No incoming webhooks yet.' : 'Create a channel to receive webhooks.'));
  for (const h of hooks) {
    const item = node('div','hookItem'), path = `${hooksPath}/${h.id}`;
    const identity = node('div','hookName');
    identity.append(node('strong','',h.name),node('small','',`#${channel(h.appid)?.name || h.appid}`));
    const controls = node('div','hookTools');
    function action(label,run) {
      const b = node('button','',label);
      b.setAttribute('aria-label',`${label} · ${h.name}`);
      b.onclick = async () => {
        b.disabled = true;
        try {await run(b);} catch (e) {report(e);}
        finally {b.disabled = false;}
      };
      controls.append(b);
      return b;
    }
    action('Copy URL',async b => copy(new URL((await api(path+'/url')).url,location.origin).href,b));
    action('Edit',() => editHook(h));
    action('Reset URL',async () => {
      if (!await confirmAction('Reset webhook URL?',`The old URL for ${h.name} will immediately stop working.`,'Reset URL')) return;
      await api(path+'/rotate','POST');
      settingsStatus('URL reset. Copy the new URL to your sender.');
    });
    action('Delete',async () => {
      if (!await confirmAction('Delete webhook?',`Stop deliveries from ${h.name}. Its existing messages will stay in history.`,'Delete')) return;
      await api(path,'DELETE');
      if ($('hookForm').dataset.id === h.id) $('hookForm').hidden = true;
      await hooks();
      settingsStatus('Webhook deleted.');
    }).className = 'danger';
    item.append(hookAvatar(h.name,h.avatar_url),identity,controls);
    list.append(item);
  }
}
$('displayName').oninput = () => {
  const name = $('displayName').value.trim() || account.name;
  $('previewName').textContent = name;
  if (!account.avatar) picture($('profileAvatar'),name);
};
$('profileForm').onsubmit = async e => {
  e.preventDefault();
  try {
    updateAccount(await api('/api/profile','PUT',{displayName:$('displayName').value}));
    settingsStatus('Profile saved.');
  } catch(e) { report(e); }
};
$('changeAvatar').onclick = () => $('avatarFile').click();
async function avatarChange(file) {
  const draft = $('displayName').value;
  const form = new FormData();
  if (file) form.set('file',file);
  try {
    updateAccount(await api('/api/profile/avatar',file?'POST':'DELETE',file ? form : undefined));
    $('displayName').value = draft;
    $('displayName').oninput();
    settingsStatus(file?'Avatar updated.':'Avatar removed.');
  } catch(e) {report(e);}
}
$('avatarFile').onchange = async () => {
  const file = $('avatarFile').files[0];
  $('avatarFile').value = '';
  if (!file) return;
  try {
    // Crop and shrink large camera photos locally before sending to the Pi.
    const img = new Image();
    img.src = URL.createObjectURL(file);
    try { await img.decode(); } finally { URL.revokeObjectURL(img.src); }
    const canvas = node('canvas');
    canvas.width = canvas.height = 256;
    const side = Math.min(img.naturalWidth,img.naturalHeight);
    canvas.getContext('2d').drawImage(img,(img.naturalWidth-side)/2,(img.naturalHeight-side)/2,side,side,0,0,256,256);
    const blob = await new Promise(done => canvas.toBlob(done,'image/png'));
    if (!blob) throw new Error();
    await avatarChange(blob);
  } catch {settingsStatus('Unable to read this image. Choose a PNG, JPEG, GIF or WebP.',true);}
};
$('removeAvatar').onclick = () => avatarChange(null);
$('changePassword').onsubmit = async e => {
  e.preventDefault();
  const form = e.currentTarget;
  try {
    await api('/current/user/password','POST',Object.fromEntries(new FormData(form)));
    form.reset();
    settingsStatus('Password updated. This browser is still signed in.');
  } catch (e) {report(e);}
};
function alertsEnabled() {
  return 'Notification' in window && Notification.permission === 'granted' &&
    localStorage.getItem('alerts:'+account.id) === 'yes';
}
function alertState() {
  const supported = 'Notification' in window && window.isSecureContext;
  const enabled = supported && alertsEnabled();
  const denied = supported && Notification.permission === 'denied';
  $('alerts').hidden = !supported;
  $('alertCard').hidden = enabled;
  $('enableAlerts').hidden = !supported;
  $('alertHint').textContent = !supported ? 'Use HTTPS and a browser with desktop notifications.' :
    denied ? 'Allow notifications in your browser’s site settings.' : 'Get desktop alerts when this tab is in the background.';
  $('notifyToggle').textContent = enabled ? 'Disable notifications' : 'Enable notifications';
}
navigator.permissions?.query({name:'notifications'}).then(permission => {
  permission.onchange = () => { if (account) alertState(); };
}).catch(() => {});
window.addEventListener('storage',e => {if (account && e.key === 'alerts:'+account.id) alertState();});
$('enableAlerts').onclick = $('notifyToggle').onclick = async () => {
  try {
    const enable = !alertsEnabled();
    if (enable && await Notification.requestPermission() !== 'granted') {
      alertState();
      return report(new Error('Allow notifications for this site in your browser settings.'));
    }
    localStorage.setItem('alerts:'+account.id,enable?'yes':'no');
    alertState();
  } catch(e) {report(e);}
};
$('newClient').onsubmit = async e => {
  e.preventDefault();
  try {
    await api('/client','POST',{name:$('device').value});
    $('device').value = '';
    settingsStatus('');
    await clients();
  } catch (e) { report(e); }
};

let socket, retryTimer, watchdog, heartbeat, attempt = 0, bootTimer;
let lastSeen = 0;
function connection(label,live=false) {
  $('connection').textContent = label;
  $('me').classList.toggle('live',live);
}
function stopSocket() {
  clearTimeout(retryTimer);
  clearTimeout(watchdog);
  clearInterval(heartbeat);
  const old = socket;
  socket = null;
  old?.close();
}
function retry() {
  stopSocket();
  if (!account) return;
  connection('Reconnecting…');
  const delay = Math.min(15000,500*2**Math.min(attempt++,5));
  retryTimer = setTimeout(() => {
    // Keep the inbox usable even if a proxy doesn't support upgrades.
    refresh().catch(report);
    connect();
  },delay);
}
function probe() {
  if (!account) return;
  if (!socket || socket.readyState > WebSocket.OPEN) return connect();
  if (socket.readyState !== WebSocket.OPEN) return;
  clearTimeout(watchdog);
  watchdog = setTimeout(retry,8000);
  socket.send('ping');
}
function connect() {
  stopSocket();
  if (!account) return;
  const url = new URL('/api/live',location.href);
  url.protocol = url.protocol === 'https:' ? 'wss:' : 'ws:';
  const ws = socket = new WebSocket(url);
  watchdog = setTimeout(retry,10000);
  ws.onopen = () => {
    if (socket !== ws) return;
    clearTimeout(watchdog);
    lastSeen = Date.now();
    attempt = 0;
    connection('Connected',true);
    heartbeat = setInterval(probe,20000);
    // Subscribe before fetching the snapshot, including on reconnection.
    refresh().catch(() => { if (socket === ws) retry(); });
  };
  ws.onclose = () => { if (socket === ws) retry(); };
  ws.onmessage = ({data}) => {
    if (socket !== ws) return;
    lastSeen = Date.now();
    if (data === 'pong') {clearTimeout(watchdog); return;}
    if (data === 'channels' || data === 'history') return void refresh().catch(report);
    if (data === 'read') return void syncChannels().catch(report);
    const m = JSON.parse(data);
    if (m.type === 'response') {
      incoming?.responses.set(m.id,m.response);
      const row = $('messages').querySelector(`article[data-id="${m.id}"] .responses`);
      row?.replaceWith(responseRow(m.id,m.response,selected === 'trash' ? [] : undefined));
      return;
    }
    if (document.hidden && channel(m.appid)) {
      try {
        if (alertsEnabled()) {
          const popup = new Notification(m.title || m.extras?.['rotify::sender']?.username || channel(m.appid).name,{body:m.message,tag:`rotify-${m.id}`});
          popup.onclick = () => {window.focus(); closeChannel(); choose(m.appid); popup.close();};
        }
      } catch { /* Some mobile browsers only support push via a service worker. */ }
    }
    if (incoming && (!incoming.target || incoming.target===m.appid)) incoming.messages.push(m);
    if (!channel(m.appid) || $('search').value) return void refresh().catch(report);
    if (!selected || m.appid === selected) {
      const stick = bottom();
      append(m);
      if (stick) feed.scrollTop = feed.scrollHeight;
      $('jump').hidden = bottom();
      markRead();
    }
    clearTimeout(refreshTimer);
    refreshTimer = setTimeout(() => syncChannels().catch(report),200);
  };
}
function resume() {
  if (!account) return;
  alertState();
  if (Date.now()-lastSeen > 35000) connect();
  else probe();
}
window.addEventListener('online',resume);
window.addEventListener('pagehide',stopSocket);
window.addEventListener('pageshow',e => { if (e.persisted) resume(); });
document.addEventListener('visibilitychange',() => { if (!document.hidden) resume(); });
// Refresh the rolling cookie even on a quiet, continuously open dashboard.
setInterval(() => { if (account) api('/current/user').catch(report); },6*3600000);

function showLogin(first) {
  setup = first;
  $('authTitle').textContent = first ? 'Set up Rotify' : 'Welcome back';
  $('authHint').textContent = first ? 'Enter the code from the file shown in the server terminal. Choose a password with at least 12 characters.' : 'Sign in to your notifications.';
  $('setupField').hidden = !first;
  $('setupCode').required = first;
  $('credentials').hidden = false;
  $('signIn').textContent = first ? 'Create account' : 'Sign in';
  $('password').autocomplete = first?'new-password':'current-password';
  $('password').minLength = first?12:1;
  finishStartup();
  $('gate').hidden = false;
  $(first?'setupCode':'username').focus();
}
function signedOut() {
  account = null;
  clearTimeout(readTimer);
  clearTimeout(refreshTimer);
  stopSocket();
  document.body.classList.add('locked','starting');
  for (const dialog of document.querySelectorAll('dialog[open]')) dialog.close();
  // Clear drafts, cached tokens and private UI state on a real sign-out.
  location.reload();
}
function finishStartup() {
  $('startupStatus').hidden = true;
  document.body.classList.remove('starting');
}
async function activate(user, restoring = false) {
  updateAccount(user);
  alertState();
  $('login').reset();
  if (restoring) await refresh().catch(report);
  if (!account) return;
  document.body.classList.remove('locked');
  finishStartup();
  connect();
  if (!restoring) refresh().catch(report);
}
$('reveal').onclick = () => {
  $('password').type = $('password').type === 'password' ? 'text' : 'password';
  $('reveal').textContent = $('password').type === 'password' ? 'Show' : 'Hide';
};
$('logout').onclick = async () => {
  clearTimeout(readTimer);
  try { await api('/auth/logout','POST'); signedOut(); }
  catch(e) {report(e);}
};
$('login').onsubmit = async e => {
  e.preventDefault();
  $('signIn').disabled = true;
  $('loginError').textContent = '';
  const name = /Firefox/.test(navigator.userAgent)?'Firefox':/Edg\//.test(navigator.userAgent)?'Edge':/Chrome/.test(navigator.userAgent)?'Chrome':/Safari/.test(navigator.userAgent)?'Safari':'Browser';
  try {
    const data = {username:$('username').value.trim(),password:$('password').value,name};
    if (setup) data.setupCode = $('setupCode').value.trim();
    await activate(await api(setup?'/api/setup':'/auth/local/login','POST',data));
  } catch(e) {
    if (setup && e.status===403) {
      $('loginError').textContent = 'Check the setup code and use the local server address. Reload if setup is already complete.';
      return;
    }
    $('loginError').textContent = e.status===401?'Incorrect username or password.':e.message;
  } finally { $('signIn').disabled = false; }
};
async function boot() {
  clearTimeout(bootTimer);
  const waiting = setTimeout(() => {
    $('startupStatus').textContent = 'Connecting to Rotify…';
    $('startupStatus').hidden = false;
  },650);
  try {
    const user = await api('/current/user').catch(e => {
      if (e.status === 401) return null;
      throw e;
    });
    if (user) await activate(user,true);
    else showLogin((await api('/api/setup')).setup);
  } catch {
    $('startupStatus').textContent = 'Reconnecting to Rotify…';
    $('startupStatus').hidden = false;
    bootTimer = setTimeout(boot,2000);
  } finally {
    clearTimeout(waiting);
  }
}
boot();
