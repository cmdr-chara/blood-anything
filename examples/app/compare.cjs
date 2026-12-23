// Run from the repository root with dependencies installed alongside this file.
const esbuild = require("esbuild")
const { chromium } = require("playwright-core")
const { pathToFileURL } = require("node:url")
const path = require("node:path")
const assert = require("node:assert/strict")

async function main() {
  const bundle = esbuild.buildSync({
    stdin: {
      contents: "import React from 'react'; import {createRoot} from 'react-dom/client'; import Desk from './Desk.jsx'; createRoot(document.body).render(<Desk/>);",
      resolveDir: __dirname, loader: "jsx",
    },
    bundle: true, write: false,
  }).outputFiles[0].text
  const browser = await chromium.launch({executablePath: process.env.CHROME || "/usr/bin/chromium"})
  try {
    for (const [width, height] of [[390,844],[1280,800]]) {
      const ctx = await browser.newContext({viewport:{width,height}, hasTouch: width < 500})
      const original = await ctx.newPage()
      const port = await ctx.newPage()
      const errors = []
      for (const p of [original,port]) p.on("pageerror", e => errors.push(e.message))
      await original.addScriptTag({content:bundle})
      await original.waitForSelector("output")
      await port.goto(pathToFileURL(path.resolve(process.argv[2])).href)
      await port.waitForSelector('body[data-ready="yes"]')
      const snapshot = p=>p.locator("h1,h2,p,output,button").allTextContents()
      const compare = async () => {
        assert.deepEqual(await snapshot(port), await snapshot(original))
        assert.ok(await port.evaluate(()=>document.documentElement.scrollWidth <= innerWidth))
      }
      await compare()
      const sequence=[0,2,2,1,1,3,2,0]
      for (const button of sequence) {
        for (const p of [original,port]) {
          const el=p.getByRole("button").nth(button)
          if (width<500) await el.tap()
          else await el.click()
        }
        await compare()
      }
      assert.deepEqual(errors,[])
      console.log(width,height,"React and Blood matched",sequence.length+1,"states")
      await ctx.close()
    }
  } finally {await browser.close()}
}
main().catch(e=>{console.error(e);process.exitCode=1})
