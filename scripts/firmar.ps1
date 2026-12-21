# Firma dist\MercBave.exe con un certificado propio (autofirmado).
# El certificado queda en el almacen del usuario; no se guarda en el repo.
param([string]$Exe = "$PSScriptRoot\..\dist\MercBave.exe")
$subject = "CN=MercBave"
$cert = Get-ChildItem Cert:\CurrentUser\My -CodeSigningCert | Where-Object Subject -eq $subject | Select-Object -First 1
if (-not $cert) {
  $cert = New-SelfSignedCertificate -Type CodeSigningCert -Subject $subject -KeyAlgorithm RSA -KeyLength 3072 -HashAlgorithm SHA256 -CertStoreLocation Cert:\CurrentUser\My -NotAfter (Get-Date).AddYears(3)
}
$r = Set-AuthenticodeSignature -FilePath $Exe -Certificate $cert -HashAlgorithm SHA256 -TimestampServer "http://timestamp.digicert.com"
$r | Format-List Status, StatusMessage
Export-Certificate -Cert $cert -FilePath "$PSScriptRoot\..\dist\MercBave.cer" | Out-Null
