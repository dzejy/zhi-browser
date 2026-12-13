const path = require('node:path')
const fs = require('node:fs')
const { fixture } = require('./harness.cjs')
module.exports = (name) =>
  fixture(name, (req, res) => {
    if (req.url === '/sun.png') {
      res.writeHead(200, { 'Content-Type': 'image/png' })
      return res.end(fs.readFileSync(path.join(__dirname, '../../resources/icon.png')))
    }
    res.writeHead(200, { 'Content-Type': 'text/html;charset=utf-8', 'Cache-Control': 'no-store' })
    res.end(
      '<title>' +
        req.url.split('?')[0] +
        '</title><link rel=icon href="data:,"><style>body{margin:20px}a,span,img,input{display:block;margin-bottom:16px;width:210px;font-size:18px}img{width:52px}#drop{width:420px;height:180px;background:#cdf}</style><a id="link" href="/dropped">Read article</a><span id="text">Zhi selected 45</span><img id="photo" src="/sun.png"><input id="field"/><div id="drop"></div>'
    )
  })
