const { app, BrowserWindow } = require('electron');
app.commandLine.appendSwitch('disable-features', 'HardwareMediaKeyHandling,');
app.whenReady().then(() => {
  const w = new BrowserWindow({ show: false, width: 900, height: 600, webPreferences: { sandbox: false, spellcheck: false } });
  w.once('ready-to-show', () => { if (process.env.PROTECT) w.setContentProtection(true); w.show(); });
  w.loadFile(process.env.PAGE);
});
