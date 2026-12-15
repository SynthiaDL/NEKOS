[CmdletBinding()]
param(
    [Parameter(Mandatory)][ipaddress]$Address,
    [string]$Directory = ".nekos/mobile",
    [string]$OpenSSL = "openssl"
)
$ErrorActionPreference = 'Stop'
$ip = $Address.IPAddressToString
if ($ip -notmatch '^(10\.|192\.168\.|172\.(1[6-9]|2[0-9]|3[01])\.|127\.)') {
    throw "Expected a private IPv4 address or loopback"
}
function Invoke-WebOpenSSL {
    & $OpenSSL @args
    if ($LASTEXITCODE -ne 0) { throw "OpenSSL failed ($LASTEXITCODE)" }
}
$trimmedDir = $Directory.TrimEnd('\','/')
if (-not $trimmedDir) { throw "Use a dedicated real directory" }
if (-not [IO.Path]::IsPathRooted($trimmedDir)) {
    $prefix = ""
    foreach ($part in ($trimmedDir -split '[\\/]')) {
        if (-not $part -or $part -eq '.') { continue }
        $prefix = if ($prefix) { Join-Path $prefix $part } else { $part }
        if ((Test-Path -LiteralPath $prefix) -and ((Get-Item -LiteralPath $prefix -Force).Attributes -band [IO.FileAttributes]::ReparsePoint)) {
            throw "Use a dedicated real directory"
        }
    }
}
$resolvedPath = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($trimmedDir)
if ((Test-Path -LiteralPath $resolvedPath) -and ((Get-Item -LiteralPath $resolvedPath -Force).Attributes -band [IO.FileAttributes]::ReparsePoint)) {
    throw "Use a dedicated real directory"
}
$dir = [IO.Directory]::CreateDirectory($resolvedPath)
if ($dir.Attributes -band [IO.FileAttributes]::ReparsePoint) { throw "Use a dedicated real directory" }
$known = @('root-key.pem','root.crt','root.srl','server-key.pem','server.csr','server.ext','server.pem')
foreach ($item in Get-ChildItem -LiteralPath $dir.FullName -Force) {
    if ($item.Name -notin $known -or $item.PSIsContainer -or ($item.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
        throw "Use a dedicated certificate directory"
    }
}
$identity = [Security.Principal.WindowsIdentity]::GetCurrent().User
$acl = New-Object Security.AccessControl.DirectorySecurity
$acl.SetAccessRuleProtection($true,$false)
$acl.AddAccessRule([Security.AccessControl.FileSystemAccessRule]::new($identity,'FullControl','ContainerInherit,ObjectInherit','None','Allow'))
if ($PSVersionTable.PSEdition -eq 'Core') {
    [IO.FileSystemAclExtensions]::SetAccessControl($dir,$acl)
} else {
    $dir.SetAccessControl($acl)
}
Push-Location -LiteralPath $dir.FullName
try {
    if (!(Test-Path root-key.pem) -and !(Test-Path root.crt)) {
        Invoke-WebOpenSSL req -x509 -newkey ec -pkeyopt ec_paramgen_curve:secp384r1 -nodes -keyout root-key.pem -out root.crt -days 3650 -sha384 -subj '/CN=NEKOS Home Root' -addext 'basicConstraints=critical,CA:TRUE,pathlen:0' -addext 'keyUsage=critical,keyCertSign,cRLSign'
    }
    if (!(Test-Path root-key.pem) -or !(Test-Path root.crt)) { throw "Incomplete root certificate pair" }
    @("subjectAltName=IP:$ip","basicConstraints=critical,CA:FALSE","keyUsage=critical,digitalSignature","extendedKeyUsage=serverAuth") | Set-Content server.ext -Encoding ascii
    Invoke-WebOpenSSL req -new -newkey ec -pkeyopt ec_paramgen_curve:secp384r1 -nodes -keyout server-key.pem -out server.csr -sha384 -subj '/CN=NEKOS'
    Invoke-WebOpenSSL x509 -req -in server.csr -CA root.crt -CAkey root-key.pem -CAcreateserial -days 365 -sha384 -extfile server.ext -out server.pem
    Invoke-WebOpenSSL verify -CAfile root.crt -purpose sslserver -verify_ip $ip server.pem
    Write-Host "Install ONLY $($dir.FullName)\root.crt on the device you use to play"
} finally {
    Pop-Location
}
