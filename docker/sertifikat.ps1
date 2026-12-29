# Windows ishonadigan sertifikatlarni docker/certs ga chiqaradi.
# Tashkilot tarmog'i HTTPS'ni o'z sertifikati bilan tekshirsa, image yig'ish uchun shu kerak.
$ErrorActionPreference = 'Stop'
$target = Join-Path $PSScriptRoot 'certs\windows.crt'
$found = Get-ChildItem Cert:\CurrentUser\Root, Cert:\CurrentUser\CA |
    Where-Object { $_.NotAfter -gt (Get-Date) } |
    Sort-Object Thumbprint -Unique
$pem = foreach ($certificate in $found) {
    $body = [Convert]::ToBase64String($certificate.RawData, 'InsertLineBreaks') -replace "`r", ''
    "-----BEGIN CERTIFICATE-----`n$body`n-----END CERTIFICATE-----`n"
}
[IO.File]::WriteAllText($target, (-join $pem))
Write-Host "$(@($found).Count) ta sertifikat yozildi: $target"
