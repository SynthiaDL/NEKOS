import { createHash } from 'node:crypto'

// Pin the external SDK before adapting its legacy Emscripten glue. Never
// execute an importer-supplied JS module to discover its exports.
const upstream = '33d9ea5d34b7dfb2bb1fad9be89570b4462278d93d02883b6e98bb3311313b208d04fb3a89a93eb2459f9d7e7072ccaa'
export const integrity = (data: string | Buffer) => createHash('sha384').update(data).digest('hex')

export function prepareDriver(input: string) {
  const text = input.replaceAll('\r\n', '\n')
  if (integrity(text) !== upstream) throw Error('FreeMoteDriver.js 版本不匹配')
  // The ADV client uses only the SDK's exported C bindings. The loader,
  // generated wrappers and dynamic export lookup are unnecessary under CSP.
  const body = text
    .replace(/function craftInvokerFunction\(.*?(?=function ensureOverloadTable)/s,
      'function craftInvokerFunction(){return function(){throw Error("embind unavailable")}}')
    .replace(/function createNamedFunction\(name,body\).*?(?=function extendError)/s,
      'function createNamedFunction(name,body){return body}')
    .replace(/function makeDynCaller\(dynCall\).*?(?=var fp;if)/s,
      'function makeDynCaller(dynCall){return function(){return dynCall(rawFunction,...arguments)}}')
    .replace('try{func=eval("_"+ident)}catch(e){}', '')
    .replace('eval.call(null,x)', 'throw Error("dynamic loading disabled")')
    .replace(/cwrap=function cwrap\(ident,returnType,argTypes\).*?return eval\(funcstr\)\}/s,
      'cwrap=function(ident,t,args){return function(){return ccall(ident,t,args,arguments)}}')
  if (/\beval\b|new Function\(|new_\(Function/.test(body)) throw Error('驱动仍依赖动态代码执行')
  const exports = ['GL', 'EmoteDriver_Start', ...Array.from(body.matchAll(/function (Emote(?:Player|Device)_\w+)\(/g), m => m[1])]
  return '// Local FreeMote SDK adaptation for NEKOS: static CSP bindings, isolated heap.\n' +
    'document.currentScript.createDevice = function(EmoteModule){\n' +
    body + '\nreturn {' + exports.join(',') + '}\n}\n'
}
