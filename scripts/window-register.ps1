param([Parameter(Mandatory)][guid]$RunId)

$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Windows.Forms
Add-Type -AssemblyName System.Drawing

$window = New-Object Windows.Forms.Form
try {
    $window.Text = "luna-cua register $RunId"
    $window.ClientSize = [Drawing.Size]::new(640, 250)
    $window.StartPosition = 'CenterScreen'
    $window.FormBorderStyle = 'FixedDialog'
    $window.MaximizeBox = $false
    $button = New-Object Windows.Forms.Button
    $button.Text = 'Register LF-204'
    $button.Location = [Drawing.Point]::new(460, 150)
    $button.Size = [Drawing.Size]::new(140, 50)
    $label = New-Object Windows.Forms.Label
    $label.Text = 'Registered: 0'
    $label.AutoSize = $true
    $label.Location = [Drawing.Point]::new(20, 20)
    $script:count = 0
    $button.Add_Click({
        $script:count++
        $label.Text = "Registered: $script:count"
        [Console]::WriteLine("ledger $script:count")
    })
    $window.Controls.AddRange(@($button, $label))
    [Windows.Forms.Application]::Run($window)
} finally {
    $window.Dispose()
}
