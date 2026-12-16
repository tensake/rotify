import MarkdownIt from '/markdown.mjs';

const markdown = MarkdownIt({html:false,breaks:true,linkify:true});
markdown.validateLink = url => /^https?:\/\//i.test(url);
const discord = MarkdownIt({html:false,breaks:true,linkify:true}).disable(['image','table']);
discord.validateLink = markdown.validateLink;

// Parse Discord-specific tokens before Markdown's link rules, never inside
// inline code or fenced code. Raw HTML stays disabled for both dialects.
// markdown-it normally consumes pipes as part of a plain text run.
const plainText = discord.inline.ruler.getRules('')[0];
discord.inline.ruler.at('text',(state,silent) => {
  if (state.env.inSpoiler) return plainText(state,silent);
  if (!(state.nextPipe >= state.pos)) {
    const next = state.src.indexOf('||',state.pos);
    state.nextPipe = next < 0 ? state.src.length : next;
  }
  const max = state.posMax;
  state.posMax = Math.min(max,state.nextPipe);
  const consumed = plainText(state,silent);
  state.posMax = max;
  return consumed;
});
discord.inline.ruler.before('text','discord',(state,silent) => {
  const from = state.pos;
  if (state.src.startsWith('||',from) && !state.env.inSpoiler) {
    const end = state.src.indexOf('||',from+2);
    if (end <= from+2 || end+2 > state.posMax) return false;
    if (!silent) {
      state.push('spoiler','mark',0).content = state.src.slice(from+2,end);
    }
    state.pos = end+2;
    return true;
  }
  if (state.src[from] !== '<') return false;
  const match = /^<t:(-?\d{1,12})(?::([tTdDfFRsS]))?>/.exec(state.src.slice(from,from+24));
  if (!match || from+match[0].length > state.posMax) return false;
  if (!silent) state.push('timestamp','time',0).content = match[0];
  state.pos += match[0].length;
  return true;
});
discord.renderer.rules.spoiler = (tokens,i) => `<mark>${discord.renderInline(tokens[i].content,{inSpoiler:true})}</mark>`;
discord.renderer.rules.timestamp = (tokens,i) => `<time>${discord.utils.escapeHtml(tokens[i].content)}</time>`;
for (const type of ['strong_open','strong_close']) {
  discord.renderer.rules[type] = (tokens,i,options,env,renderer) => {
    if (tokens[i].markup === '__') tokens[i].tag = 'u';
    return renderer.renderToken(tokens,i,options);
  };
}

function timestamp(el) {
  const [,seconds,style='f'] = el.textContent.slice(1,-1).split(':');
  const date = new Date(Number(seconds)*1000);
  const options = {t:['','short'],T:['','medium'],d:['short'],D:['long'],
    f:['long','short'],F:['full','short'],s:['short','short'],S:['short','medium']};
  el.title = date.toLocaleString();
  el.dateTime = date.toISOString();
  if (style === 'R') {
    const delta = (date-Date.now())/1000;
    const [unit,n] = [['year',31536000],['month',2592000],['day',86400],['hour',3600],
      ['minute',60],['second',1]].find(([,n]) => Math.abs(delta)>=n) || ['second',1];
    el.textContent = new Intl.RelativeTimeFormat().format(Math.round(delta/n),unit);
  } else {
    const [dateStyle,timeStyle] = options[style];
    el.textContent = date.toLocaleString(undefined,{dateStyle:dateStyle||undefined,timeStyle});
  }
}

export function format(el,value,rich=false) {
  el.classList.add('markdown');
  const html = (rich ? discord : markdown).render(value);
  if (el.setHTML) el.setHTML(html);
  else el.innerHTML = html; // markdown-it escapes raw HTML and validates link destinations
  for (const a of el.querySelectorAll('a')) {
    a.rel = 'noreferrer';
    a.target = '_blank';
  }
  for (const img of el.querySelectorAll('img')) {
    img.loading = 'lazy';
    img.referrerPolicy = 'no-referrer';
  }
  if (!rich) return;
  for (const time of el.querySelectorAll('time')) timestamp(time);
  for (const mark of el.querySelectorAll('mark')) {
    const reveal = document.createElement('button');
    reveal.type = 'button';
    reveal.textContent = 'Reveal spoiler';
    reveal.className = 'spoiler';
    mark.replaceWith(reveal);
    reveal.onclick = () => reveal.replaceWith(...mark.childNodes);
  }
}

export function webURL(url) {
  if (typeof url !== 'string' || !/^https?:\/\//i.test(url)) return '';
  try {return new URL(url).href;} catch {return '';}
}

export function renderEmbeds(container,list,files,showImage) {
  const used = new Set();
  if (!Array.isArray(list)) return used;
  function add(parent,tag,cls,value) {
    const el = document.createElement(tag);
    el.className = cls;
    if (typeof value === 'string') el.textContent = value;
    parent.append(el);
    return el;
  }
  function link(parent,cls,text,url) {
    const href = webURL(url);
    const el = add(parent,href ? 'a' : 'strong',cls,text);
    if (href) { el.href = href; el.target = '_blank'; el.rel = 'noreferrer'; }
  }
  function media(parent,cls,url,alt='',zoom=false) {
    let src = webURL(url);
    if (typeof url === 'string' && url.startsWith('attachment://')) {
      const file = files?.find?.(f => f.filename === url.slice(13));
      if (file && (/^\/attachments\/[a-f0-9]+\.\w+$/.test(file.url) || file.preview instanceof File)) {
        src = file.url;
        used.add(src);
        alt = file.description || alt;
      }
    }
    if (!src) return;
    const holder = zoom ? add(parent,'button',cls) : parent;
    const img = add(holder,'img',zoom ? '' : cls);
    img.alt = alt;
    img.referrerPolicy = 'no-referrer';
    img.loading = 'lazy';
    img.src = src;
    if (zoom) {
      holder.type = 'button';
      holder.onclick = () => showImage(src,alt);
    }
  }
  for (const e of list) {
    if (!e || typeof e !== 'object') continue;
    const card = add(container,'div','embedCard');
    if (Number.isInteger(e.color)) card.style.borderLeftColor = '#'+e.color.toString(16).padStart(6,'0');
    const main = add(card,'div','embedMain');
    if (e.author?.name) {
      const author = add(main,'div','embedBy');
      media(author,'embedIcon',e.author.icon_url);
      link(author,'',e.author.name,e.author.url);
    }
    if (e.title) link(main,'embedTitle',e.title,e.url);
    if (typeof e.description === 'string') format(add(main,'div','body'),e.description,true);
    if (Array.isArray(e.fields) && e.fields.length) {
      const fields = add(main,'dl','embedFields');
      for (const f of e.fields) {
        const field = add(fields,'div',f?.inline ? 'inline' : '');
        if (typeof f?.name === 'string') format(add(field,'dt','body'),f.name,true);
        if (typeof f?.value === 'string') format(add(field,'dd','body'),f.value,true);
      }
    }
    media(card,'embedThumb',e.thumbnail?.url,e.thumbnail?.description || 'Thumbnail',true);
    media(card,'embedImage',e.image?.url,e.image?.description || e.title || 'Embedded image',true);
    if (e.footer?.text || e.timestamp) {
      const foot = add(card,'div','embedFoot');
      media(foot,'embedIcon',e.footer?.icon_url);
      if (e.footer?.text) add(foot,'span','',e.footer.text);
      const date = new Date(e.timestamp);
      if (e.timestamp && Number.isFinite(+date)) {
        if (e.footer?.text) foot.append('·');
        add(foot,'time','',date.toLocaleString()).dateTime = date.toISOString();
      }
    }
  }
  return used;
}
