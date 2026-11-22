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
    $edit = New-Object Windows.Forms.TextBox
    $edit.AccessibleName = 'Draft reference'
    $edit.Location = [Drawing.Point]::new(20, 55)
    $edit.Size = [Drawing.Size]::new(300, 30)
    $pointer = New-Object Windows.Forms.TextBox
    $pointer.AccessibleName = 'Pointer surface'
    $pointer.Multiline = $true
    $pointer.ReadOnly = $true
    $pointer.Location = [Drawing.Point]::new(20, 105)
    $pointer.Size = [Drawing.Size]::new(300, 110)
    $edit.Add_KeyDown({
        if ($_.KeyCode -eq [Windows.Forms.Keys]::End) {
            [Console]::WriteLine('key End')
        }
    })
    $pointer.Add_MouseWheel({ [Console]::WriteLine("wheel $($_.Delta)") })
    $pointer.Add_MouseDown({ $script:downX = $_.X })
    $pointer.Add_MouseUp({
        if ($null -ne $script:downX -and $_.X -gt $script:downX + 10) {
            [Console]::WriteLine('drag right')
        }
        $script:downX = $null
    })
    $script:count = 0
    $button.Add_Click({
        $script:count++
        $label.Text = "Registered: $script:count"
        [Console]::WriteLine("ledger $script:count")
    })
    $window.Controls.AddRange(@($button, $label, $edit, $pointer))
    [Windows.Forms.Application]::Run($window)
} finally {
    $window.Dispose()
}
