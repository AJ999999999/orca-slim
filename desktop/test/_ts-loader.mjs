import fs from 'node:fs'
import module from 'node:module'
import { fileURLToPath } from 'node:url'

let installed = false

export function installTsImportHooks() {
  if (installed) return
  installed = true
  module.registerHooks({
    resolve(specifier, context, nextResolve) {
      if (
        (specifier.startsWith('./') || specifier.startsWith('../')) &&
        context.parentURL &&
        !/\.[a-zA-Z0-9]+$/.test(specifier)
      ) {
        const candidateUrl = new URL(`${specifier}.ts`, context.parentURL)
        if (fs.existsSync(fileURLToPath(candidateUrl))) {
          return nextResolve(candidateUrl.href, context)
        }
      }
      return nextResolve(specifier, context)
    },
  })
}
