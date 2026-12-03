param(
  [Parameter(Mandatory=$true)][string]$Agent,
  [string]$Project = ""
)
$inputText = [Console]::In.ReadToEnd()
if ($Project) {
  $inputText | pam capture --agent $Agent --project $Project --source stdin-wrapper
} else {
  $inputText | pam capture --agent $Agent --source stdin-wrapper
}
