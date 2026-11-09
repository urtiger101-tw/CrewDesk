Add-Type -AssemblyName System.Windows.Forms
Add-Type -AssemblyName System.Drawing
$bitmap=[System.Windows.Forms.Clipboard]::GetImage()
if(-not $bitmap){throw 'Browser image clipboard not available'}
$path='D:\CrewDesk\target\round10-gui\browser image.png'
$bitmap.Save($path,[System.Drawing.Imaging.ImageFormat]::Png)
$bitmap.Dispose()
$paths=New-Object System.Collections.Specialized.StringCollection
$null=$paths.Add($path)
[System.Windows.Forms.Clipboard]::SetFileDropList($paths)
[System.Windows.Forms.Clipboard]::GetDataObject().GetFormats() | ConvertTo-Json
