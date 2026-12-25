import assert from 'node:assert/strict';
import fs from 'node:fs';

/**
 * electron-builder calls this with the WiX project of the MSI. It fits the
 * package to the MSI of versions up to 0.9, which it replaces, where
 * electron-builder has no option for it.
 */
export default function msiProjectCreated(file) {
  let project = fs.readFileSync(file, 'utf8');
  const replace = (text, replacement) => {
    assert.equal(project.split(text).length, 2, `Not once in ${file}: ${text}`);
    project = project.replace(text, () => replacement);
  };

  // The MSI of the old versions is in US English by its properties and in no
  // language by its summary. Windows Installer then does not find it when it
  // looks for a language, and both versions would be installed.
  replace('<MajorUpgrade ', '<MajorUpgrade IgnoreLanguage="yes" ');
  // `menuCategory` names a folder in the Start menu and one in Program Files.
  // The app goes right into the latter: the autostart entry and the links that
  // the user has made point there.
  replace(
    '<Directory Id="APPLICATIONFOLDER" Name="rust-srec-desktop"/>',
    '<Directory Id="APPLICATIONFOLDER"/>',
  );
  // The old version leaves its links behind when another one replaces it. Those
  // in the Start menu and on the desktop have the names of the new ones.
  replace(
    '</File>',
    '</File><RemoveFile Id="oldUninstallLink" Name="Uninstall rust-srec.lnk" On="install"/>',
  );
  // Windows Installer compares the files before it removes the old version. By
  // default it leaves out those that are older in the new one, such as a
  // library that came with a newer Electron, and they would then be missing.
  replace(
    '<Property Id="DISABLEADVTSHORTCUTS" Value="1"/>',
    '<Property Id="DISABLEADVTSHORTCUTS" Value="1"/><Property Id="REINSTALLMODE" Value="amus"/>',
  );
  fs.writeFileSync(file, project);
}
