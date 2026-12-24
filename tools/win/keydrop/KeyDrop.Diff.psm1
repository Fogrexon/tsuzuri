<#
.SYNOPSIS
  Tsuzuri 高速入力（キー取りこぼし）試験の共通ロジック。

.DESCRIPTION
  送信した文字列と受信した文字列の差分を判定する純粋な関数群。
  Windows API を呼ばないので、Linux の pwsh でも自己試験（Test-KeyDropLogic）が動く。
  送出そのものは Invoke-KeyDropTest.ps1 が行う。

  判定の考え方:
    - 欠け   : 期待にあって対応が付かない文字
    - 余剰   : 実際にあって対応が付かない文字
    - 入れ替わり : 多重集合が同じで並びだけ違う場合の食い違い文字数
  多重集合が違う場合は LCS で対応を付け、欠け/余剰として数える。
#>

Set-StrictMode -Version Latest

function New-RomajiCorpus {
    <#
    .SYNOPSIS
      再現可能なローマ字文字列を作る。
    .DESCRIPTION
      .NET の Random は実装系（Framework / Core）で列が変わるため使わない。
      自前の LCG で語を選び、必ず指定長ちょうどにする。
      末尾が空白にならないよう、最後だけ調整する。
    #>
    [OutputType([string])]
    param(
        [ValidateRange(1, 100000)][int]$Length = 200,
        [int]$Seed = 20261224,
        [switch]$IncludeSpace
    )

    $words = @(
        'koreha', 'tsuzuri', 'no', 'shiken', 'desu', 'romaji', 'nyuryoku', 'tori',
        'koboshi', 'wo', 'shiraberu', 'tameno', 'bunshou', 'de', 'aru', 'sokudo',
        'kaete', 'nando', 'mo', 'kurikaesu', 'toki', 'ni', 'moji', 'ga', 'kakenai',
        'koto', 'nai', 'ka', 'tashikameru', 'tadashii', 'kekka', 'kiroku', 'suru',
        'mise', 'dou', 'shimbun', 'shinbun', 'kya', 'kiya', 'gakkou', 'zutto',
        'matcha', 'chotto', 'ttsu', 'tsuki', 'hyouji', 'nyuuryoku', 'sokudo', 'sagyou'
    )

    $state = [long]($Seed -band 0x7FFFFFFF)
    if ($state -eq 0) { $state = 1 }
    $builder = New-Object System.Text.StringBuilder

    while ($builder.Length -lt $Length) {
        # LCG: 1103515245 * x + 12345 (mod 2^31)
        $state = ([long]1103515245 * $state + 12345) % 2147483648
        $index = [int]($state % $words.Count)
        if ($builder.Length -gt 0 -and $IncludeSpace) { [void]$builder.Append(' ') }
        [void]$builder.Append($words[$index])
    }

    $text = $builder.ToString()
    if ($text.Length -gt $Length) { $text = $text.Substring(0, $Length) }

    # 末尾が空白／途中で切れて母音だけ残る等は気にしないが、末尾空白だけは避ける
    if ($text.Length -gt 0 -and $text[$text.Length - 1] -eq ' ') {
        $text = $text.Substring(0, $text.Length - 1) + 'n'
    }
    return $text
}

function Get-CharMultiset {
    param([AllowEmptyString()][string]$Text)
    $map = @{}
    foreach ($ch in $Text.ToCharArray()) {
        $key = [string]$ch
        if ($map.ContainsKey($key)) { $map[$key] = $map[$key] + 1 } else { $map[$key] = 1 }
    }
    return $map
}

function Get-LcsTable {
    <#
      最長共通部分列の長さ表。200x200 程度なら十分速い。
    #>
    param([char[]]$Expected, [char[]]$Actual)
    $n = $Expected.Length
    $m = $Actual.Length
    $dp = New-Object 'int[,]' ($n + 1), ($m + 1)
    for ($i = 1; $i -le $n; $i++) {
        for ($j = 1; $j -le $m; $j++) {
            if ($Expected[$i - 1] -eq $Actual[$j - 1]) {
                $dp[$i, $j] = $dp[($i - 1), ($j - 1)] + 1
            }
            else {
                $up = $dp[($i - 1), $j]
                $left = $dp[$i, ($j - 1)]
                if ($up -ge $left) { $dp[$i, $j] = $up } else { $dp[$i, $j] = $left }
            }
        }
    }
    return , $dp
}

function Compare-KeyDropText {
    <#
    .SYNOPSIS
      送信文字列（期待）と受信文字列（実際）の差分を判定する。
    .OUTPUTS
      PSCustomObject: ExpectedLength, ActualLength, Equal, MatchedLength,
      MissingCount, MissingChars, ExtraCount, ExtraChars, MisplacedCount,
      FirstMismatchIndex, Class
    #>
    param(
        [Parameter(Mandatory)][AllowEmptyString()][string]$Expected,
        [Parameter(Mandatory)][AllowEmptyString()][string]$Actual
    )

    $e = $Expected.ToCharArray()
    $a = $Actual.ToCharArray()

    $equal = ($Expected -ceq $Actual)
    $firstMismatch = -1
    $limit = [Math]::Min($e.Length, $a.Length)
    for ($i = 0; $i -lt $limit; $i++) {
        if ($e[$i] -cne $a[$i]) { $firstMismatch = $i; break }
    }
    if ($firstMismatch -lt 0 -and $e.Length -ne $a.Length) { $firstMismatch = $limit }

    $mapE = Get-CharMultiset -Text $Expected
    $mapA = Get-CharMultiset -Text $Actual
    $allKeys = @($mapE.Keys) + @($mapA.Keys) | Sort-Object -Unique

    $missing = New-Object System.Text.StringBuilder
    $extra = New-Object System.Text.StringBuilder
    $missingCount = 0
    $extraCount = 0
    $multisetEqual = $true

    foreach ($key in $allKeys) {
        $ce = 0; if ($mapE.ContainsKey($key)) { $ce = $mapE[$key] }
        $ca = 0; if ($mapA.ContainsKey($key)) { $ca = $mapA[$key] }
        if ($ce -gt $ca) {
            $multisetEqual = $false
            $delta = $ce - $ca
            $missingCount += $delta
            [void]$missing.Append(([string]$key) * $delta)
        }
        elseif ($ca -gt $ce) {
            $multisetEqual = $false
            $delta = $ca - $ce
            $extraCount += $delta
            [void]$extra.Append(([string]$key) * $delta)
        }
    }

    $matched = 0
    if ($e.Length -gt 0 -and $a.Length -gt 0) {
        $dp = Get-LcsTable -Expected $e -Actual $a
        $matched = $dp[$e.Length, $a.Length]
    }

    $misplaced = 0
    if ($multisetEqual) {
        # 同じ文字の集合で並びだけ違う → 食い違う位置を数える
        for ($i = 0; $i -lt $limit; $i++) {
            if ($e[$i] -cne $a[$i]) { $misplaced++ }
        }
    }

    $class = 'equal'
    if (-not $equal) {
        if (-not $multisetEqual) {
            if ($missingCount -gt 0 -and $extraCount -gt 0) { $class = 'mixed' }
            elseif ($missingCount -gt 0) { $class = 'missing' }
            else { $class = 'extra' }
        }
        else { $class = 'reorder' }
    }

    return [pscustomobject]@{
        ExpectedLength      = $e.Length
        ActualLength        = $a.Length
        Equal               = $equal
        MatchedLength       = $matched
        MissingCount        = $missingCount
        MissingChars        = $missing.ToString()
        ExtraCount          = $extraCount
        ExtraChars          = $extra.ToString()
        MisplacedCount      = $misplaced
        FirstMismatchIndex  = $firstMismatch
        Class               = $class
    }
}

function Get-KeyDropVerdict {
    <#
    .SYNOPSIS
      1 本の試験結果から合否を出す。合否基準は docs/TESTS.md 2.3。
    #>
    param(
        [Parameter(Mandatory)]$Diff,
        [int]$ExpectedHookCount = -1,
        [int]$ActualHookCount = -1,
        [int]$SentCount = -1,
        [int]$AcceptedCount = -1
    )

    $reasons = New-Object System.Collections.Generic.List[string]
    if ($Diff.MissingCount -ne 0) { $reasons.Add("欠け $($Diff.MissingCount) 文字") }
    if ($Diff.ExtraCount -ne 0) { $reasons.Add("余剰 $($Diff.ExtraCount) 文字") }
    if ($Diff.MisplacedCount -ne 0) { $reasons.Add("順序入れ替わり $($Diff.MisplacedCount) 文字") }
    if ($SentCount -ge 0 -and $AcceptedCount -ge 0 -and $SentCount -ne $AcceptedCount) {
        $reasons.Add("SendInput 受理不足 $AcceptedCount/$SentCount")
    }
    if ($ExpectedHookCount -ge 0 -and $ActualHookCount -ge 0 -and $ExpectedHookCount -ne $ActualHookCount) {
        $reasons.Add("フック受信不足 $ActualHookCount/$ExpectedHookCount")
    }

    return [pscustomobject]@{
        Pass    = ($reasons.Count -eq 0)
        Reasons = @($reasons)
    }
}

function Format-KeyDropDiff {
    <#
    .SYNOPSIS
      失敗時の目視用に、最初の不一致位置の前後を出す。
    #>
    param(
        [Parameter(Mandatory)][AllowEmptyString()][string]$Expected,
        [Parameter(Mandatory)][AllowEmptyString()][string]$Actual,
        [int]$Context = 12
    )

    $index = 0
    $limit = [Math]::Min($Expected.Length, $Actual.Length)
    while ($index -lt $limit -and $Expected[$index] -ceq $Actual[$index]) { $index++ }

    $from = [Math]::Max(0, $index - $Context)
    $lenE = [Math]::Min($Expected.Length - $from, $Context * 2 + 1)
    $lenA = [Math]::Min($Actual.Length - $from, $Context * 2 + 1)
    if ($lenE -lt 0) { $lenE = 0 }
    if ($lenA -lt 0) { $lenA = 0 }

    $ePart = ''
    if ($lenE -gt 0) { $ePart = $Expected.Substring($from, $lenE) }
    $aPart = ''
    if ($lenA -gt 0) { $aPart = $Actual.Substring($from, $lenA) }

    $caret = (' ' * ($index - $from)) + '^'
    $lines = @(
        "位置 $index で不一致",
        "期待: …$ePart…",
        "実際: …$aPart…",
        "      $caret"
    )
    return ($lines -join [Environment]::NewLine)
}

function Test-KeyDropLogic {
    <#
    .SYNOPSIS
      差分判定と文字列生成の自己試験。Windows 不要。
    .DESCRIPTION
      既知の欠け／重複／入れ替わりを作って、期待どおりに分類できるか確かめる。
      ハーネスを実機で回す前に、この試験を通しておく。
    #>
    $cases = New-Object System.Collections.Generic.List[object]

    $base = New-RomajiCorpus -Length 200 -Seed 20261224
    $cases.Add([pscustomobject]@{
            Name     = 'corpus-length'
            Ok       = ($base.Length -eq 200)
            Detail   = "長さ $($base.Length)"
        })
    $cases.Add([pscustomobject]@{
            Name     = 'corpus-deterministic'
            Ok       = ($base -ceq (New-RomajiCorpus -Length 200 -Seed 20261224))
            Detail   = '同じ seed で同じ文字列'
        })
    $cases.Add([pscustomobject]@{
            Name     = 'corpus-no-trailing-space'
            Ok       = (-not $base.EndsWith(' '))
            Detail   = '末尾空白なし'
        })
    $cases.Add([pscustomobject]@{
            Name     = 'corpus-seed-differs'
            Ok       = ($base -cne (New-RomajiCorpus -Length 200 -Seed 7))
            Detail   = 'seed 7 で別文字列'
        })

    $d = Compare-KeyDropText -Expected $base -Actual $base
    $cases.Add([pscustomobject]@{ Name = 'identical'; Ok = ($d.Equal -and $d.MissingCount -eq 0 -and $d.ExtraCount -eq 0 -and $d.MisplacedCount -eq 0); Detail = "class=$($d.Class)" })

    # 隣接文字が同じだと差分位置がずれるので、必ず異なる位置を選ぶ
    $p = 0
    while ($p -lt ($base.Length - 1) -and $base[$p] -ceq $base[$p + 1]) { $p++ }

    $dropped = $base.Remove($p, 1)
    $d = Compare-KeyDropText -Expected $base -Actual $dropped
    $cases.Add([pscustomobject]@{ Name = 'one-drop'; Ok = ($d.MissingCount -eq 1 -and $d.ExtraCount -eq 0 -and $d.FirstMismatchIndex -eq $p); Detail = "class=$($d.Class) first=$($d.FirstMismatchIndex) miss='$($d.MissingChars)'" })

    $duplicated = $base.Insert($p, [string]$base[$p])
    $d = Compare-KeyDropText -Expected $base -Actual $duplicated
    $cases.Add([pscustomobject]@{ Name = 'one-duplicate'; Ok = ($d.ExtraCount -eq 1 -and $d.MissingCount -eq 0 -and $d.FirstMismatchIndex -eq ($p + 1)); Detail = "class=$($d.Class) extra='$($d.ExtraChars)'" })

    $swapped = $base.Substring(0, $p) + $base[$p + 1] + $base[$p] + $base.Substring($p + 2)
    $d = Compare-KeyDropText -Expected $base -Actual $swapped
    $cases.Add([pscustomobject]@{ Name = 'adjacent-swap'; Ok = ($d.MissingCount -eq 0 -and $d.ExtraCount -eq 0 -and $d.MisplacedCount -eq 2 -and $d.Class -eq 'reorder'); Detail = "class=$($d.Class) misplaced=$($d.MisplacedCount)" })

    $truncated = $base.Substring(0, 190)
    $d = Compare-KeyDropText -Expected $base -Actual $truncated
    $cases.Add([pscustomobject]@{ Name = 'truncated-tail'; Ok = ($d.MissingCount -eq 10 -and $d.FirstMismatchIndex -eq 190); Detail = "class=$($d.Class) miss=$($d.MissingCount)" })

    $d = Compare-KeyDropText -Expected $base -Actual ''
    $cases.Add([pscustomobject]@{ Name = 'empty-actual'; Ok = ($d.MissingCount -eq 200 -and $d.Class -eq 'missing'); Detail = "class=$($d.Class) miss=$($d.MissingCount)" })

    $d = Compare-KeyDropText -Expected '' -Actual ''
    $cases.Add([pscustomobject]@{ Name = 'both-empty'; Ok = ($d.Equal); Detail = "class=$($d.Class)" })

    $verdict = Get-KeyDropVerdict -Diff (Compare-KeyDropText -Expected $base -Actual $base) -SentCount 400 -AcceptedCount 400 -ExpectedHookCount 200 -ActualHookCount 200
    $cases.Add([pscustomobject]@{ Name = 'verdict-pass'; Ok = $verdict.Pass; Detail = ($verdict.Reasons -join ',') })

    $verdict = Get-KeyDropVerdict -Diff (Compare-KeyDropText -Expected $base -Actual $dropped) -SentCount 400 -AcceptedCount 400 -ExpectedHookCount 200 -ActualHookCount 199
    $cases.Add([pscustomobject]@{ Name = 'verdict-fail'; Ok = (-not $verdict.Pass -and $verdict.Reasons.Count -ge 2); Detail = ($verdict.Reasons -join ',') })

    $format = Format-KeyDropDiff -Expected $base -Actual $dropped
    $cases.Add([pscustomobject]@{ Name = 'format-diff'; Ok = ($format -match "位置 $p") ; Detail = '不一致位置の表示' })

    return $cases.ToArray()
}
