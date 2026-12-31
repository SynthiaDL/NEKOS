// Exercise the shipped reader against a changing, offline host. The two
// tabs share a pairing. Save and turn IDs deliberately overlap across hosts.
import assert from 'node:assert/strict'
import {join} from 'node:path'
import type {Page} from 'playwright-core'
import layout from '../tests/fixtures/config/assets/characters/v1-internal/manifest.json' with {type:'json'}
import { readPortraitManifest } from './adv-portraits.ts'
import type {Snapshot} from '../web/protocol/boundary.ts'

export async function checkWorkspaceChange(source:Page, url:string) {
  const context=await source.context().browser()!.newContext({
    ignoreHTTPSErrors:true, serviceWorkers:'block', reducedMotion:'reduce', viewport:{width:1280,height:800},
  })
  context.setDefaultTimeout(8000)
  const errors:string[]=[]
  context.on('page',tab=>tab.on('pageerror',e=>errors.push(e.message)))
  const home=new URL('/',url).href
  const shot=async(page:Page,name:string)=>{
    if(process.env.NEKOS_TEST_SCREENSHOTS)
      await page.screenshot({path:join(process.env.NEKOS_TEST_SCREENSHOTS,name+'.png')})
  }
  let host='lemon', version=1, count=2, save='A', player='店长'
  const catalogs:string[]=[]
  const pairs:string[]=[]
  let last:Snapshot['last']={id:null,status:null,notice:null}
  let retry:Snapshot['retry']=null
  let receipt:Snapshot['receipt']=null
  const commands:string[]=[]
  const time='2026-09-04T08:00:00+09:00'
  const title=()=>({lemon:'柠檬茶室',peach:'白桃书屋',mint:'薄荷花园'})[host]
  const passage='[窗边的桌上摆着一壶热茶。玻璃上起了一层薄雾，雨点顺着窗框滑下来。'+
    '街口的面包店刚刚开门，门前停着一辆送货的自行车。送货员收起雨伞，把一摞牛皮纸袋搬进了店里。'+
    '茶壶里的叶子慢慢舒展开来。屋里很安静，只听得见小钟走动的声音。'+
    '过了一会儿，门外响起脚步声。有人在门垫上蹭了蹭鞋底，把伞挂在门边，轻轻敲了两下门。'+
    '柜台后的人抬起头，合上账本，从架子上取下第二只杯子。]'
  const sync=(tab:Page)=>tab.evaluate(()=>{window.dispatchEvent(new Event('online'))})
  const ready=async(tab:Page)=>{
    await tab.locator('#link[data-ok=true]').waitFor()
    await tab.locator('#pages').getByText(title()+'的灯亮了。',{exact:false}).waitFor({state:'attached'})
    await tab.locator('#menu').click()
    await tab.locator('#home [data-page=guide]').click()
    await tab.locator('#content-notice').waitFor()
    assert.equal(await tab.locator('#content-notice').textContent(),title())
    await tab.locator('#panel [data-action=close]').click()
    await tab.locator('#panel').evaluate(el=>!(el as HTMLDialogElement).open)
  }
  try {
    await context.route('**/content.json',route=>{
      const {portraits}=readPortraitManifest(structuredClone(layout))
      portraits.actors[0].id=host
      catalogs.push(host)
      return route.fulfill({headers:{'X-NEKOS-Host':host},json:{notice:title(),portraits}})
    })
    await context.route('**/api/**',async route=>{
      const request=route.request()
      switch(new URL(request.url()).pathname){
        case '/api/pair': {
          const {token}:{token:string}=request.postDataJSON()
          pairs.push(token)
          host=token
          count=2
          version++
          return route.fulfill({json:{}})
        }
        case '/api/state': {
          const session={id:save,scene:title(),player,count,time,options:null}
          const status=receipt?.id===request.headers()['x-request']?receipt:null
          return route.fulfill({headers:{'X-NEKOS-Host':host},json:{
            version:String(version),session,active:null,roster:[],readyBackgrounds:[],pendingBackgrounds:[],last,receipt:status,retry,
          }})
        }
        case '/api/history': {
          const frame={camera:'normal',cue:'cut',action:null,staging:null,actors:[{id:host,x:50,focus:true,expression:null}]}
          const turns=Array.from({length:count},(_,i)=>({
            turn:i+1,time,input:'',backgrounds:['/adv/living-morning.png'],transitions:[null],direction:host==='lemon'?null:[frame],
            body:i===0?passage:
              i===1?'['+title()+'的灯亮了。]':'[来客推门走了进来。]',
          }))
          return route.fulfill({json:{assets:{backgrounds:[],portraits:false},opening:null,openingTime:null,openingBackground:null,before:0,turns}})
        }
        case '/api/events': return route.fulfill({status:204})
        case '/api/command': {
          const {id,input}:{id:string;input:string}=request.postDataJSON()
          commands.push(input)
          version++
          if(input===':retry'&&retry?.origin){
            receipt={id,status:'completed',retryOf:retry.origin}
            retry=null
            count++
          }else{
            receipt={id,status:'failed'}
            if(input==='第一份正文')retry={origin:id,kind:'turn',input}
          }
          last={id,status:receipt.status,notice:null}
          return route.fulfill({status:202,json:{accepted:id}})
        }
        default: return route.fulfill({status:404})
      }
    })
    const page=await context.newPage()
    await page.goto(home)
    await ready(page)
    const draft=page.locator('#draft')
    // A different failed operation must not bind its editor to the first retry.
    const send=async(input:string)=>{
      await draft.fill(input)
      await page.locator('#send').click()
      await page.locator('#draft:enabled').waitFor()
    }
    await send('第一份正文')
    const retryButton=page.locator('#composer [data-run=":retry"]')
    await retryButton.waitFor()
    await send(':adv-retry 0')
    await retryButton.click()
    await page.locator('#accept').click()
    await page.locator('#turn-3').waitFor()
    assert.equal(await draft.inputValue(),':adv-retry 0')
    assert.deepEqual(commands,['第一份正文',':adv-retry 0',':retry'])
    // This tab missed a switch back to A followed by a role change.
    await draft.fill('留在原档的草稿')
    await page.locator('#composer [data-page=ideas]').click()
    await page.locator('#hint').fill('甲的建议方向')
    await page.locator('#panel [data-action=close]').click()
    save='B'; player='乙'; version++
    await sync(page)
    await page.locator('#identity').getByText('乙').waitFor()
    save='A'; player='丙'; version++
    await sync(page)
    await page.locator('#identity').getByText('丙').waitFor()
    assert.equal(await draft.inputValue(),'留在原档的草稿')
    await page.locator('#composer [data-page=ideas]').click()
    assert.equal(await page.locator('#hint').inputValue(),'')
    await page.locator('#panel [data-action=close]').click()
    // Keep the long page and its scroll offset while a different tab appends.
    const mode=page.locator('#mode')
    await mode.click()
    await page.locator('#adv [data-action=history]').click()
    await page.locator('#adv-log [data-page-index="0"]').click()
    const oldPage=page.locator('#adv[data-page="1-0"][data-complete=true] .adv-line')
    await oldPage.waitFor()
    const offset=await oldPage.evaluate(el=>{el.scrollTop=48;return el.scrollTop})
    assert(offset>0)
    await mode.click()
    count++;version++
    await sync(page)
    await page.locator('#turn-4').waitFor()
    const latest=page.locator('#story-latest')
    if(await latest.isVisible())await latest.click()
    await mode.click()
    await oldPage.waitFor()
    assert.equal(await oldPage.evaluate(el=>el.scrollTop),offset)
    await page.locator('#adv [data-action=latest]').waitFor()
    await page.locator('#adv .adv-bg').evaluate((el:HTMLImageElement)=>el.decode())
    await shot(page,'adv-restored')
    await mode.click()
    assert.deepEqual(catalogs,['lemon'])
    // Same-document invite, then a new invite handled by a different tab.
    await page.evaluate(()=>{location.hash='peach'})
    await ready(page)
    assert.equal(await draft.inputValue(),'')
    const other=await context.newPage()
    await other.goto(home)
    await ready(other)
    await other.evaluate(()=>{location.hash='mint'})
    await ready(other)
    await page.bringToFront()
    await sync(page)
    await ready(page)
    await page.locator('#menu').click()
    await page.locator('#home [data-page=guide]').click()
    await page.locator('#content-notice').waitFor()
    await shot(page,'repaired-content')
    assert.deepEqual(pairs,['peach','mint'])
    assert.deepEqual(catalogs,['lemon','peach','peach','mint','mint'])
    assert.deepEqual(errors,[])
  } finally {
    await context.close()
  }
}
