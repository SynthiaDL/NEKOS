const assets=['/','/app.js','/app.css','/192.png','/512.png','/manifest.webmanifest',
  '/dialog.css','/adv/adv.css','/adv/replay.js'];
const name='nekos-static-20';
self.oninstall=e=>e.waitUntil(caches.open(name).then(c=>c.addAll(assets)).then(()=>self.skipWaiting()));
self.onactivate=e=>e.waitUntil(caches.keys().then(keys=>Promise.all(keys.filter(k=>k.startsWith('nekos-static-')&&k!==name).map(k=>caches.delete(k)))).then(()=>clients.claim()));
self.onfetch=e=>{
 const u=new URL(e.request.url);
 if(e.request.method==='GET'&&u.origin===location.origin&&assets.includes(u.pathname)&&!u.search)
   e.respondWith(fetch(e.request).then(r=>{
    if(r.ok){const copy=r.clone();e.waitUntil(caches.open(name).then(c=>c.put(u.pathname,copy)));}
    return r;
   }).catch(()=>caches.match(u.pathname)));
};
