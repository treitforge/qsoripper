function Test-ProcessStopped([int]$ProcessId) {
    if ($null -eq (Get-Process -Id $ProcessId -ErrorAction SilentlyContinue)) {
        return $true
    }

    if ($IsLinux) {
        # An exited process can keep its PID until its parent reaps it.
        $status = Get-Content -LiteralPath "/proc/$ProcessId/stat" -Raw -ErrorAction SilentlyContinue
        return $status -match '(?s)^\d+ \(.*\) Z '
    }

    return $false
}
