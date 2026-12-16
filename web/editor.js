import {webURL} from '/embeds.js';

const $ = id => document.getElementById(id);

// Loaded on demand. Edits stay local until Apply or Send, including object URLs.
export function editor({app,node,copy,render,message,files,options,apply}) {
  const form = $('embedForm'), list = $('embedList'), content = $('embedContent');
  const error = $('editorError'), images = [], limit = 6000;
  const events = new AbortController();
  const on = (el,type,fn) => el.addEventListener(type,fn,{signal:events.signal});
  let sequence = 0;
  content.value = message;
  $('editorChannel').textContent = `#${app.name}`;
  $('editorTitle').focus();
  form.querySelector('.editorInputs').scrollTop = 0;
  $('previewColumn').scrollTop = 0;
  form.querySelector('.studio').scrollTop = 0;
  on($('jumpPreview'),'click',() => { $('previewColumn').focus(); $('previewColumn').scrollIntoView(); });
  on($('jumpEditor'),'click',() => { content.focus(); content.scrollIntoView(); });

  function button(parent,label,run,cls='') {
    const b = node('button',cls,label);
    b.type = 'button';
    b.onclick = run;
    parent.append(b);
    return b;
  }
  function control(parent,label,key,value='',type='text',max=0) {
    const wrap = node('label','',label);
    const el = node(type==='area'?'textarea':'input');
    el.name = key;
    el.id = wrap.htmlFor = `embed-control-${++sequence}`;
    if (type==='area') el.rows = key==='description'?4:2;
    else el.type = type;
    if (type === 'checkbox') el.checked = !!value;
    else el.value = value;
    if (max) el.maxLength = max;
    if (type === 'url' || key.endsWith('_url') || key.endsWith('.url')) {
      el.placeholder = type === 'url' ? 'https://…' : 'https://… or attachment://filename';
      if (type !== 'url') el.setAttribute('list','fileNames');
      el.spellcheck = false;
    }
    wrap.append(el);
    parent.append(wrap);
    return el;
  }
  function group(parent,title,open) {
    const box = node('details');
    box.open = !!open;
    box.append(node('summary','',title));
    parent.append(box);
    return box;
  }
  function moveActions(parent,item,kind) {
    const tools = node('div','hookTools');
    for (const step of [-1,1]) {
      const b = button(tools,step<0?'↑':'↓',() => {
        const sibling = step<0 ? item.previousElementSibling : item.nextElementSibling;
        if (!sibling) return;
        if (step<0) sibling.before(item); else sibling.after(item);
        b.focus();
        preview();
      });
      b.setAttribute('aria-label',`Move ${kind} ${step<0?'up':'down'}`);
    }
    button(tools,`Remove ${kind}`,() => {
      const owner = item.parentElement;
      item.remove();
      preview();
      (kind==='field' ? owner.nextElementSibling : $('addEmbed')).focus();
    },'danger');
    parent.append(tools);
  }
  function addField(holder,f={}) {
    if (holder.children.length>=25) return;
    const item = node('div','embedField');
    holder.append(item);
    const name = control(item,'Field name','name',f.name,'text',256);
    const value = control(item,'Value','value',f.value,'area',1024);
    name.required = value.required = true;
    const line = node('div','row');
    control(line,'Inline','inline',f.inline,'checkbox');
    moveActions(line,item,'field');
    item.append(line);
    return name;
  }
  function add(e={}) {
    if (list.children.length>=10) return;
    const card = group(list,'Embed',true);
    const first = node('div','embedHeading');
    card.append(first);
    control(first,'Color','color','#'+(e.color??0x9485ff).toString(16).padStart(6,'0'),'color');
    const title = control(first,'Title','title',e.title,'text',256);
    control(card,'Title URL','url',e.url,'url',2048);
    control(card,'Description','description',e.description,'area',4096);
    const by = group(card,'Author',e.author);
    control(by,'Author name','author.name',e.author?.name,'text',256);
    control(by,'Author URL','author.url',e.author?.url,'url',2048);
    control(by,'Author icon','author.icon_url',e.author?.icon_url,'text',2048);
    const fields = group(card,'Fields',e.fields?.length);
    const holder = node('div','fieldList');
    fields.append(holder);
    for (const field of e.fields || []) addField(holder,field);
    button(fields,'+ Add field',() => {addField(holder)?.focus(); preview();});
    const media = group(card,'Images',e.image || e.thumbnail);
    for (const key of ['thumbnail','image']) {
      const label = key==='image'?'Large image':'Thumbnail';
      control(media,label+' URL',key+'.url',e[key]?.url,'text',2048);
      control(media,label+' alt text',key+'.description',e[key]?.description,'text',1024);
    }
    const footer = group(card,'Footer and time',e.footer || e.timestamp);
    control(footer,'Footer text','footer.text',e.footer?.text,'text',2048);
    control(footer,'Footer icon','footer.icon_url',e.footer?.icon_url,'text',2048);
    let local = '';
    if (e.timestamp) {
      const d = new Date(e.timestamp);
      local = new Date(+d-d.getTimezoneOffset()*60000).toISOString().slice(0,16);
    }
    control(footer,'Timestamp · local time','timestamp',local,'datetime-local');
    moveActions(card,card,'embed');
    return title;
  }
  function collect() {
    const embeds = [];
    let count = 0;
    for (const card of list.children) {
      const e = {};
      for (const el of card.querySelectorAll('input,textarea')) {
        if (el.closest('.embedField')) continue;
        const v = el.value.trim();
        if (!v) continue;
        const [key,sub] = el.name.split('.');
        if (key === 'timestamp') e.timestamp = new Date(v).toISOString();
        else if (key === 'color') e.color = parseInt(v.slice(1),16);
        else if (sub) (e[key] ??= {})[sub] = v;
        else e[key] = v;
        if (['title','description','author.name','footer.text'].includes(el.name)) count += v.length;
      }
      for (const item of card.querySelectorAll('.embedField')) {
        const [name,inline] = item.querySelectorAll('input');
        const value = item.querySelector('textarea').value.trim();
        (e.fields ??= []).push({name:name.value.trim(),value,inline:inline.checked});
        count += name.value.trim().length+value.length;
      }
      card.querySelector('summary').textContent = `Embed ${embeds.length+1}${e.title?' · '+e.title:''}`;
      const holder = card.querySelector('.fieldList');
      holder.nextElementSibling.disabled = holder.childElementCount>=25;
      embeds.push(e);
    }
    return {embeds,count};
  }
  function preview() {
    error.textContent = '';
    const {embeds,count} = collect();
    $('addEmbed').disabled = embeds.length>=10;
    $('embedCount').textContent = `${embeds.length}/10 · ${count}/${limit}`;
    $('embedCount').classList.toggle('danger',count>limit);
    const row = render({
      appid:app.id, date:Date.now(), title:options.title, priority:options.priority ?? app.defaultPriority,
      message:content.value.trim(),
      extras:{
        'client::display':{contentType:'text/markdown'},
        'rotify::embeds':embeds.length ? embeds : undefined, 'rotify::files':images,
        'rotify::fields':options.fields, 'rotify::actions':options.actions
      }
    },images);
    $('embedPreview').replaceChildren(row);
  }
  function fileList() {
    $('editorFiles').replaceChildren();
    $('fileNames').replaceChildren();
    for (const file of images) {
      const url = 'attachment://'+file.filename;
      $('fileNames').append(new Option(url,url));
      const item = node('div','row');
      item.append(node('code','',url));
      button(item,'Remove',() => {
        images.splice(images.indexOf(file),1);
        URL.revokeObjectURL(file.url);
        fileList();
      });
      $('editorFiles').append(item);
    }
    preview();
  }
  function attach(files) {
    const all = images.map(f=>f.preview).concat(files);
    if (all.length>4 || all.reduce((n,f)=>n+f.size,0)>8*1024*1024 ||
        all.some(f=>!/^image\/(png|gif|jpeg|webp)$/.test(f.type))) {
      error.textContent = 'Use up to four PNG, JPEG, GIF or WebP files (8 MiB total).';
      return;
    }
    for (const file of files) images.push({filename:file.name,preview:file,url:URL.createObjectURL(file)});
    fileList();
  }
  function payload() {
    const {count,embeds} = collect();
    if (count>limit) throw new Error('Shorten your embeds to 6,000 characters combined.');
    for (const [i,e] of embeds.entries()) {
      const bad = msg => {throw new Error(`Embed ${i+1}: ${msg}`);};
      if (!e.title && !e.description && !e.timestamp && !e.author && !e.fields && !e.footer && !e.image && !e.thumbnail) bad('Add some content or remove the empty embed.');
      if (e.author && !e.author.name || e.footer && !e.footer.text) bad('Add the author name or footer text for this link or icon.');
      if (e.image && !e.image.url || e.thumbnail && !e.thumbnail.url) bad('Add a URL for the image description.');
      if (e.fields?.some(f=>!f.name || !f.value)) bad('Fill in the field name and value.');
      for (const url of [e.image?.url,e.thumbnail?.url,e.author?.icon_url,e.footer?.icon_url]) {
        if (url && !webURL(url) && images.filter(f=>'attachment://'+f.filename===url).length!==1)
          bad('Use an HTTP(S) URL or a unique attached filename.');
      }
      if ([e.url,e.author?.url].some(url=>url && !webURL(url))) bad('Use HTTP(S) for links.');
    }
    return {content:content.value.trim(),embeds};
  }
  on(form,'input',preview);
  form.addEventListener('invalid',e => {
    for (let group=e.target.closest('details'); group; group=group.parentElement.closest('details')) group.open = true;
  },{capture:true,signal:events.signal});
  on($('embedFiles'),'change',e => {attach([...e.target.files]); e.target.value='';});
  on($('addEmbed'),'click',() => {add()?.focus(); preview();});
  on($('copyPayload'),'click',e => {
    try {
      const data = payload();
      if (data.content.length>2000) throw new Error('Discord message content is limited to 2,000 characters.');
      if (images.length) data.attachments = images.map(({filename},id)=>({id,filename}));
      copy(JSON.stringify(data,null,2),e.currentTarget);
    } catch (e) {error.textContent = e.message;}
  });
  on(form,'submit',e => {
    e.preventDefault();
    try {
      const data = payload(), send = e.submitter === $('sendEmbed');
      if (send && !data.content && !data.embeds.length && !images.length) throw new Error('Write a message or add an embed or image.');
      apply(data.content,data.embeds,images.map(f=>f.preview),send);
    } catch (e) {error.textContent = e.message;}
  });
  for (const e of options.extras?.['rotify::embeds'] || [{}]) add(e);
  attach(files);
  return () => {
    events.abort();
    for (const file of images) URL.revokeObjectURL(file.url);
    list.replaceChildren();
    $('editorFiles').replaceChildren();
    $('fileNames').replaceChildren();
    $('embedPreview').replaceChildren();
    form.reset();
  };
}
