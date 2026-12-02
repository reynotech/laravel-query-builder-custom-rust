<?php

/*
 * Differential oracle: generates filter, remote select and distinct cases, answers them with the
 * original PHP package (reynotech/laravel-query-builder-custom) on MySQL, and writes
 * `fixture.json` next to this file. `tests/differential.rs` replays the fixture with the Rust crate.
 * The fixture also pins the port's answer on each case that differs (`port`); this script does not
 * write it: run the Rust test with `QBC_DIFF_PIN=1` afterwards and review the diff.
 *
 *   QBC_PHP_PACKAGE=<checkout of the PHP package, after `composer install`> \
 *   QBC_PHP_PAGINATION=<`src/Illuminate/Pagination` of laravel/framework 12> \
 *   QBC_PHP_COMMIT=<its commit, optional> php tests/differential/oracle.php
 *
 * QBC_PHP_PAGINATION is only needed when the package's vendor directory has no
 * illuminate/pagination, which its composer.json does not require.
 *
 * MySQL: QBC_DIFF_MYSQL_HOST / _PORT / _USER / _PASSWORD, by default the server of the test suite.
 * The script creates one database, `qbc_diff_<pid>`, and drops it; it writes nowhere else.
 */

declare(strict_types=1);

error_reporting(E_ALL & ~E_DEPRECATED);

$package = getenv('QBC_PHP_PACKAGE') ?: '';
if ($package === '' || !is_file($package . '/vendor/autoload.php')) {
    fwrite(STDERR, "Set QBC_PHP_PACKAGE to a checkout of the PHP package with its vendor directory.\n");
    exit(1);
}
$loader = require $package . '/vendor/autoload.php';
$loader->addPsr4('ReynoTECH\\QueryBuilderCustom\\', $package . '/src', true);
// Not `class_exists`: Composer remembers a miss, and the class would stay missing.
if (!is_dir($package . '/vendor/illuminate/pagination')) {
    $pagination = getenv('QBC_PHP_PAGINATION') ?: '';
    if (!is_file($pagination . '/Paginator.php')) {
        fwrite(STDERR, "Set QBC_PHP_PAGINATION to the Illuminate/Pagination sources.\n");
        exit(1);
    }
    $loader->addPsr4('Illuminate\\Pagination\\', $pagination);
}

// --- the few Laravel helpers the package calls -------------------------------------------------

$GLOBALS['settings'] = [];
$GLOBALS['input'] = [];

function config($key = null, $default = null)
{
    $value = $GLOBALS['settings'];
    foreach (explode('.', (string) $key) as $segment) {
        if (!is_array($value) || !array_key_exists($segment, $value)) {
            return $default;
        }
        $value = $value[$segment];
    }

    return $value;
}

function app(?string $class = null)
{
    return new $class();
}

function abort(int $code, string $message = '')
{
    throw new \Symfony\Component\HttpKernel\Exception\HttpException($code, $message);
}

if (!class_exists(\Symfony\Component\HttpKernel\Exception\HttpException::class)) {
    eval('namespace Symfony\Component\HttpKernel\Exception; class HttpException extends \RuntimeException {
        public function __construct(private int $status, string $message = "") { parent::__construct($message); }
        public function getStatusCode(): int { return $this->status; }
    }');
}

function request()
{
    return new class () {
        public function input(string $key, $default = null)
        {
            return $GLOBALS['input'][$key] ?? $default;
        }
    };
}

// Laravel turns warnings into exceptions, which answer 500.
set_error_handler(static function (int $severity, string $message, string $file, int $line): bool {
    if (!(error_reporting() & $severity)) {
        return false;
    }
    throw new \ErrorException($message, 0, $severity, $file, $line);
});

use Carbon\Carbon;
use Carbon\CarbonImmutable;
use Illuminate\Database\Capsule\Manager as Capsule;
use Illuminate\Database\Eloquent\Model;
use Illuminate\Http\Request;
use Illuminate\Pagination\CursorPaginator;
use ReynoTECH\QueryBuilderCustom\Filters\DateFilter;
use ReynoTECH\QueryBuilderCustom\Filters\DateTimeFilter;
use ReynoTECH\QueryBuilderCustom\Filters\NumberAdvancedFilter;
use ReynoTECH\QueryBuilderCustom\Filters\SelectAdvancedFilter;
use ReynoTECH\QueryBuilderCustom\Filters\StringAdvancedFilter;
use ReynoTECH\QueryBuilderCustom\RemoteSelect;
use ReynoTECH\QueryBuilderCustom\SpatieV2FilterRequestAdapter;
use ReynoTECH\QueryBuilderCustom\Traits\HasQueryDefinition;
use Spatie\QueryBuilder\AllowedFilter;
use Spatie\QueryBuilder\QueryBuilder;
use Spatie\QueryBuilder\QueryBuilderRequest;

const TODAY = '2026-03-10';

class Record extends Model
{
    use HasQueryDefinition;

    protected $table = 'records';
    public $timestamps = false;

    public function queryFilters($table): array
    {
        return [
            'name',
            'note',
            'code',
            'status' => ['filter' => new SelectAdvancedFilter()],
            'qty' => ['filter' => new NumberAdvancedFilter()],
            'amount' => ['filter' => new NumberAdvancedFilter()],
            'day' => ['filter' => new DateFilter()],
        ];
    }
}

// --- data --------------------------------------------------------------------------------------

function schema(): array
{
    $rows = [
        // name, note, code, status, flag, qty, amount, big, day, at, meta
        ['Alpha', null, '7', 'active', 1, 5, '10.50', '9007199254740992', '2025-12-31', '2025-12-31 23:59:59', '{"label":"Alpha","n":5}'],
        ['alina', '', '007', 'paused', 0, 10, '15.00', '9007199254740993', '2026-01-01', '2026-01-01 00:00:00', '{"label":"Alina","n":10}'],
        ['Bob', 'memo', '7.0', 'active', 1, 20, '20.00', '12', '2026-02-28', '2026-02-28 12:00:30', '{"label":"bob","n":"20"}'],
        ['Carl', 'note', 'abc', 'archived', 0, 30, '30.00', '0', '2026-03-01', '2026-03-01 08:00:00', '{"label":"Carl","n":30.5}'],
        ['100% sure', null, null, null, 0, null, null, null, null, null, null],
        ['100xx sure', null, '10', 'true', 0, 100, '100.00', '100', '2024-02-29', '2024-02-29 12:34:56', '{"label":"100%","n":100}'],
        ['under_score', 'a_b', 'a_b', 'false', 1, -1, '-1.00', '-1', '2025-02-28', '2025-02-28 00:00:00', '{"label":"a_b"}'],
        ['underXscore', 'aXb', 'aXb', '1', 0, 1, '1.00', '1', '2026-03-02', '2026-03-02 00:00:00', '{"label":"aXb","n":1}'],
        ['A|B', 'x|y', 'A|B', '0', 1, 7, '7.00', '7', '2026-03-08', '2026-03-08 10:00:00', '{"label":"A|B","n":7}'],
        ['back\\slash', 'c:\\dir', '\\', 'active', 1, 0, '0.00', '0', '2026-03-09', '2026-03-09 23:59:59', '{"label":"back\\\\slash","n":0}'],
        ['true', 'false', 'true', 'paused', 1, 1, '1.00', '1', '2026-03-10', '2026-03-10 08:00:00', '{"label":"true","n":true}'],
        ['Ünïcode café', 'Café', 'ü', 'active', 0, 10, '10.00', '10', '2026-03-10', '2026-03-10 08:00:30', '{"label":"café","n":10.0}'],
        ["O'Brien", "it's", "'", 'paused', 0, 11, '10.51', '11', '2026-03-10', '2026-03-10 23:59:59', '{"label":"O\'Brien"}'],
        ['comma,name', 'a,b', 'a,b', 'void', 0, 12, '12.00', '12', '2026-03-11', '2026-03-11 00:00:00', '{"label":"a,b","n":12}'],
        ['  spaced  ', ' ', ' 7 ', 'active', 0, 13, '13.00', '13', '2026-03-15', '2026-03-15 12:00:00', '{"label":" spaced ","n":13}'],
        ['', null, '', '', 1, 0, '0.00', '0', '2026-01-31', '2026-01-31 00:00:00', '{"label":""}'],
    ];
    $quote = static function ($value): string {
        if ($value === null) {
            return 'null';
        }

        return is_int($value) ? (string) $value : "'" . str_replace(['\\', "'"], ['\\\\', "''"], $value) . "'";
    };
    $values = [];
    foreach ($rows as $index => $row) {
        $values[] = '(' . implode(', ', array_map($quote, array_merge([$index + 1], $row))) . ')';
    }

    return [
        'create table records (
            id int primary key, name varchar(100) not null, note varchar(100) null, code varchar(40) null,
            status varchar(20) null, flag tinyint(1) not null, qty int null, amount decimal(12,2) null,
            big bigint null, day date null, at datetime null, meta json null
        ) character set utf8mb4 collate utf8mb4_unicode_ci',
        'insert into records values ' . implode(', ', $values),
    ];
}

// --- settings ------------------------------------------------------------------------------------

/** Overrides of the package's config, in its own shape. The Rust test reads the same ones. */
function variants(): array
{
    return [
        'default' => new stdClass(),
        'custom' => [
            'filters' => [
                'defaults' => ['string' => 'bw', 'number' => 'gte', 'date' => 'gte', 'select' => 'neq'],
                'operator_aliases' => ['Contains' => 'con', 'mayor' => 'gt', 'before' => 'lt'],
            ],
        ],
        'delimiters' => ['filters' => ['delimiter' => '::', 'separator' => ';']],
        'v2' => ['filters' => ['spatie_v2' => ['enabled' => true]]],
    ];
}

function useConfig(string $package, string $variant): void
{
    $defaults = require $package . '/config/query_builder_custom.php';
    $overrides = json_decode(json_encode(variants()[$variant]), true);
    $GLOBALS['settings'] = [
        'app' => ['timezone' => 'UTC'],
        'query_builder_custom' => array_replace_recursive($defaults, $overrides),
        'query-builder' => ['parameters' => ['filter' => 'filter', 'sort' => 'sort']],
    ];
}

// --- cases ---------------------------------------------------------------------------------------

function parameter(string $key, string $value): string
{
    return $key . '=' . rawurlencode($value);
}

/** The ways one request carries a value to one filter. */
function flatCases(string $filter, string $column, string $variant, array $operators, array $values, array $raw): array
{
    $cases = [];
    $delimiter = $variant === 'delimiters' ? '::' : '|';
    $add = static function (string $query) use (&$cases, $filter, $column, $variant): void {
        $cases[] = ['kind' => 'filter', 'config' => $variant, 'filter' => $filter, 'column' => $column, 'query' => $query];
    };
    foreach ($operators as $operator) {
        foreach ($values as $value) {
            $value = $variant === 'delimiters' ? str_replace(',', ';', $value) : $value;
            $add(parameter('filter[x]', $operator . $delimiter . $value));
        }
    }
    foreach ($values as $value) {
        $add(parameter('filter[x]', $value));
    }
    foreach ($raw as $query) {
        $add($query);
    }

    return $cases;
}

function shapes(string $value, string $other): array
{
    $v = rawurlencode($value);
    $o = rawurlencode($other);

    return [
        'filter[x]=',
        'filter[x]=eq%7C',
        'filter[x]=%7C',
        "filter[x]=%7C$v",
        "filter[x]=eq%7C$v%7C$o",
        "filter[x]=zz%7C$v",
        "filter[x]=$v%7C$o",
        'filter[x]=true',
        'filter[x]=false',
        "filter[x][]=$v",
        "filter[x][]=eq&filter[x][]=$v",
        "filter[x][]=EQ&filter[x][]=$v",
        "filter[x][]=in&filter[x][]=$v%2C$o",
        "filter[x][]=zz&filter[x][]=$v",
        "filter[x][]=$v&filter[x][]=$o",
        'filter[x][]=eq',
        'filter[x][]=null',
        'filter[x][]=',
        "filter[x][a]=$v",
        "filter[x][0]=in&filter[x][1][]=$v&filter[x][1][]=$o",
        "filter[x][0]=eq&filter[x][1]=$v&filter[x][2]=$o",
        'filter[y]=1',
    ];
}

function cases(): array
{
    $cases = [];

    $stringOps = ['eq', 'neq', 'con', 'ncon', 'e', 'ne', 'missing', 'null', 'nnull', 'bw', 'ew', 'nbw', 'new', 'in', 'nin', 'CON', 'zz'];
    $stringValues = ['Alpha', 'al', 'ALINA', '%', '_', '\\', '100%', 'a_b', '', ' ', 'a,b', 'Alpha, Bob', 'A|B', 'true', 'false', "O'Brien", 'cafe', ' spaced ', '7'];
    foreach (['name', 'note', 'meta->label'] as $column) {
        $cases = array_merge($cases, flatCases('string', $column, 'default', $stringOps, $stringValues, shapes('Alpha', 'Bob')));
    }

    $numberOps = ['eq', 'neq', 'lt', 'lte', 'gt', 'gte', 'bw', 'in', 'nin', 'null', 'nnull', 'zz'];
    $numberValues = ['10', '10.5', '20.00', '0', '-1', '1e1', ' 10 ', '10,20', '20,10', '10,20,30', 'abc', '', '9007199254740993', '7', '30.5', '1,abc', '.5', '10.50000000000000001'];
    foreach (['qty', 'amount', 'big', 'meta->n', 'code'] as $column) {
        $cases = array_merge($cases, flatCases('number', $column, 'default', $numberOps, $numberValues, shapes('10', '20')));
    }

    $selectOps = ['eq', 'neq', 'in', 'nin', 'null', 'nnull', 'zz'];
    $selectValues = ['active', 'paused', 'archived', 'active,paused', 'active,zzz', '', 'true', 'false', '1', '0', '10', 'Active', 'abc', '9007199254740993'];
    foreach (['status', 'flag', 'qty', 'big'] as $column) {
        $cases = array_merge($cases, flatCases('select', $column, 'default', $selectOps, $selectValues, shapes('active', 'paused')));
    }
    foreach (['status', 'flag'] as $column) {
        $cases = array_merge($cases, flatCases('select_values', $column, 'default', $selectOps, $selectValues, shapes('active', 'paused')));
    }

    $dateOps = ['eq', 'neq', 'lt', 'lte', 'gt', 'gte', 'bw', 'in', 'relative', 'my', 'myn', 'bmy', 'null', 'nnull', 'zz'];
    $dateValues = [
        '10/03/2026', '01/01/2026', '31/12/2025', '29/02/2024', '31/02/2026', '2026-03-10', '1/3/2026',
        '10/03/2026,11/03/2026', '11/03/2026,10/03/2026', '01/01/2026,zzz', '01/01/2026,10/03/2026,11/03/2026', '',
        'today', 'yesterday', 'last_7_days', 'last_30_days', 'this_week', 'last_week', 'this_month', 'last_month',
        'this_year', 'last_year', 'Today', 'last-7-days', 'next_week', '03/2026', '3/2026', '13/2026', '01/2026,03/2026',
        'null', '31/12/9999',
    ];
    foreach (['day', 'at'] as $column) {
        $cases = array_merge($cases, flatCases('date', $column, 'default', $dateOps, $dateValues, shapes('10/03/2026', '11/03/2026')));
    }
    $momentValues = [
        '10/03/2026 08:00 am', '10/03/2026 11:59 pm', '11/03/2026 12:00 am', '10/03/2026 08:00 am,11/03/2026 12:00 am',
        '10/03/2026', '10/03/2026 8:00 am', '10/03/2026 20:00', '', 'today', 'last_week', '03/2026', '01/2026,03/2026',
    ];
    $cases = array_merge($cases, flatCases('datetime', 'at', 'default', $dateOps, $momentValues, shapes('10/03/2026 08:00 am', '11/03/2026 12:00 am')));

    // Aliases and configured default operators.
    $aliases = ['contains', 'CONTAINS', 'mayor', 'before', 'eq', 'zz'];
    foreach ([
        ['string', 'name', ['Al', 'a', 'A|B', 'zz']],
        ['number', 'qty', ['10', 'abc']],
        ['select', 'status', ['active', 'zz']],
        ['date', 'day', ['10/03/2026', 'zz']],
    ] as [$filter, $column, $values]) {
        $cases = array_merge($cases, flatCases($filter, $column, 'custom', $aliases, $values, shapes($values[0], $values[1])));
    }

    // Another delimiter and separator.
    foreach ([
        ['string', 'name', ['eq', 'con', 'in', 'nin'], ['Alpha', 'Alpha,Bob', 'A|B', 'eq|Alpha']],
        ['number', 'qty', ['eq', 'bw', 'in'], ['10', '10,20']],
        ['date', 'day', ['eq', 'bw', 'in'], ['10/03/2026', '10/03/2026,11/03/2026']],
    ] as [$filter, $column, $operators, $values]) {
        $cases = array_merge($cases, flatCases($filter, $column, 'delimiters', $operators, $values, ['filter[x]=eq%7CAlpha']));
    }

    $v2 = static function (string $filter, string $column, array $queries) use (&$cases): void {
        foreach ($queries as $query) {
            $cases[] = ['kind' => 'filter', 'config' => 'v2', 'filter' => $filter, 'column' => $column, 'query' => $query];
        }
    };
    $v2('number', 'qty', [
        'filter[x|gte]=10&filter[x|lte]=20', 'filter[x|eq]=10&filter[x|or:eq]=30', 'filter[x|eq]=1&filter[x|or:eq]=5&filter[x|lt]=3',
        'filter[x|and:gt]=5&filter[x|or:lt]=0', 'filter[x|in]=10,20', 'filter[x|bw]=10,20', 'filter[x|nin]=10,20',
        'filter[x|zz]=1', 'filter[x|gte][]=1&filter[x|gte][]=20', 'filter[x|or:eq][]=1&filter[x|or:eq][]=20',
        'filter[x]=gte%7C10&filter[x|lte]=20', 'filter[x]=&filter[x|gte]=10', 'filter[x|gte]=', 'filter[x|gte]=abc',
        'filter[x|null]=', 'filter[x|null]=&filter[x|or:eq]=10', 'filter[x|eq]=abc&filter[x|eq]=10', 'filter[x|gte]=10',
        'filter[x|gte]=10&filter[x|lte]=abc', 'filter[x|xor:eq]=1', 'filter[x|contains]=1', 'filter[x|in]=', 'filter[x|eq]=true',
        'filter[x|gt][a]=1', 'filter[x|eq]=10%7C20',
    ]);
    $v2('string', 'name', [
        'filter[x|con]=al&filter[x|or:eq]=Bob', 'filter[x|neq]=Bob&filter[x|ncon]=al', 'filter[x|in]=Alpha,Bob',
        'filter[x|eq]=true', 'filter[x|eq]=', 'filter[x|con]=%25', 'filter[x|zz]=1', 'filter[x|e]=', 'filter[x|eq]=A%7CB',
        'filter[x]=Al&filter[x|or:eq]=Bob', 'filter[x|con]=', 'filter[x|bw]=A&filter[x|ew]=a',
    ]);
    $v2('select_values', 'status', [
        'filter[x|eq]=active', 'filter[x|eq]=void', 'filter[x|in]=active,paused', 'filter[x|neq]=active&filter[x|nnull]=',
        'filter[x|eq]=', 'filter[x|in]=',
    ]);
    $v2('date', 'day', [
        'filter[x|gte]=01/03/2026&filter[x|lte]=10/03/2026', 'filter[x|gte]=01/03/2026&filter[x|lte]=2026-03-10',
        'filter[x|eq]=10/03/2026&filter[x|or:eq]=11/03/2026', 'filter[x|relative]=today&filter[x|or:null]=',
        'filter[x|bw]=01/03/2026,10/03/2026', 'filter[x|in]=10/03/2026,11/03/2026', 'filter[x|my]=03/2026',
        'filter[x|eq]=zzz', 'filter[x|gte]=', 'filter[x|neq]=10/03/2026',
    ]);

    $condition = static fn (string $op, mixed $value, array $more = []) => array_merge(['type' => 'condition', 'op' => $op, 'value' => $value], $more);
    $group = static fn (string $operator, array $children, array $more = []) => array_merge(['type' => 'group', 'operator' => $operator, 'children' => $children], $more);
    $expression = static function (string $filter, string $column, array $payloads) use (&$cases): void {
        foreach ($payloads as $payload) {
            $json = is_string($payload) ? $payload : json_encode($payload, JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE);
            $cases[] = ['kind' => 'filter', 'config' => 'v2', 'filter' => $filter, 'column' => $column, 'query' => parameter('filter[x|expr]', $json)];
        }
    };
    $values = [10, '10', 10.5, true, false, null, '', 'abc', [10, 20], '10,20', [], [null]];
    $numberExpressions = [];
    foreach (['eq', 'neq', 'gte', 'in', 'nin', 'bw', 'null', 'nnull', 'zz'] as $op) {
        foreach ($values as $value) {
            $numberExpressions[] = $condition($op, $value);
        }
    }
    array_push(
        $numberExpressions,
        $group('or', [$condition('eq', 10), $condition('gt', 25)]),
        $group('and', [$condition('gte', 5), $condition('lte', 20)], ['not' => true]),
        $group('or', [$group('and', [$condition('gte', 5), $condition('lt', 10)]), $condition('eq', 30, ['not' => true])]),
        $condition('eq', 10, ['not' => true]),
        $group('xor', [$condition('eq', 1)]),
        $group('and', []),
        $condition('eq', 1, ['not' => 'yes']),
        $condition('eq', 1, ['extra' => 1]),
        ['type' => 'condition', 'operator' => 'eq', 'value' => 10],
        ['type' => 'condition', 'op' => 'eq'],
        'not json',
        '[]',
        '1',
    );
    $expression('number', 'qty', $numberExpressions);

    $stringExpressions = [];
    foreach (['eq', 'neq', 'con', 'ncon', 'bw', 'ew', 'in', 'nin', 'null', 'e'] as $op) {
        foreach (['Alpha', 'al', '', '%', true, false, null, 7, ['Alpha', 'Bob'], 'Alpha,Bob', []] as $value) {
            $stringExpressions[] = $condition($op, $value);
        }
    }
    $stringExpressions[] = $group('or', [$condition('eq', 'Alpha'), $condition('eq', 'Bob')], ['not' => true]);
    $expression('string', 'name', $stringExpressions);

    $selectExpressions = [];
    foreach (['eq', 'neq', 'in', 'nin', 'null'] as $op) {
        foreach (['active', 'void', '', true, false, null, ['active', 'paused'], []] as $value) {
            $selectExpressions[] = $condition($op, $value);
        }
    }
    $expression('select', 'status', $selectExpressions);
    $expression('select_values', 'status', $selectExpressions);

    $dateExpressions = [];
    foreach (['eq', 'neq', 'lt', 'gte', 'bw', 'in', 'relative', 'my', 'myn', 'bmy', 'null'] as $op) {
        foreach (['10/03/2026', '31/02/2026', '', 'today', '03/2026', null, 'null', 10, ['10/03/2026', '11/03/2026'], '10/03/2026,11/03/2026', ['01/2026', '03/2026']] as $value) {
            $dateExpressions[] = $condition($op, $value);
        }
    }
    $expression('date', 'day', $dateExpressions);

    foreach (['', 'a', 'AL', '%', '_', '\\', '100%', ' a ', 'zzz', 'café', "O'", 'true'] as $search) {
        foreach ([1, 2, 5] as $page) {
            $cases[] = ['kind' => 'remote_select', 'config' => 'default', 'search' => $search, 'page' => (string) $page];
        }
    }
    foreach (['abc', '0', '-1', '1.9', ''] as $page) {
        $cases[] = ['kind' => 'remote_select', 'config' => 'default', 'search' => '', 'page' => $page];
    }

    foreach (['name', 'note', 'code', 'status', 'qty', 'amount', 'day', 'missing_field'] as $field) {
        foreach (['', 'a', '%', 'A,B', 'in|active,paused', 'eq|Alpha', '1', 'zz|1', '10/03/2026'] as $search) {
            $cases[] = ['kind' => 'distinct_select', 'config' => 'default', 'field' => $field, 'search' => $search];
            $cases[] = ['kind' => 'distinct_cursor', 'config' => 'default', 'field' => $field, 'search' => $search];
        }
    }

    return $cases;
}

// --- answers -------------------------------------------------------------------------------------

function filterOf(string $name): object
{
    return match ($name) {
        'string' => new StringAdvancedFilter(),
        'number' => new NumberAdvancedFilter(),
        'select' => new SelectAdvancedFilter(),
        'select_values' => new SelectAdvancedFilter(['active', 'paused']),
        'date' => new DateFilter(),
        'datetime' => new DateTimeFilter(),
    };
}

function answerFilter(array $case): array
{
    $request = Request::create('/records?' . $case['query']);
    $request = SpatieV2FilterRequestAdapter::normalize($request);
    $builder = QueryBuilder::for(Record::query(), $request)
        ->allowedFilters(AllowedFilter::custom('x', filterOf($case['filter']), $case['column']))
        ->getEloquentBuilder()
        ->orderBy('id');
    $sql = $builder->toSql();
    $bindings = array_map(
        static fn ($value) => $value === null ? null : (is_bool($value) ? (string) (int) $value : (string) $value),
        $builder->getBindings(),
    );
    $ids = $builder->pluck('id')->all();

    return ['ids' => $ids, 'sql' => $sql, 'bindings' => $bindings];
}

function scalar(mixed $value): ?string
{
    return $value === null ? null : (string) $value;
}

function answer(array $case): array
{
    if ($case['kind'] === 'filter') {
        return answerFilter($case);
    }
    if ($case['kind'] === 'remote_select') {
        $page = RemoteSelect::paginate(
            Record::query()->orderBy('id'),
            ['search' => $case['search'], 'page' => $case['page']],
            ['name', 'note'],
            5,
        );

        return [
            'values' => array_map(static fn (array $option) => scalar($option['value']), $page['data']),
            'page' => $page['current_page'],
            'has_more' => $page['has_more'],
        ];
    }
    if ($case['kind'] === 'distinct_select') {
        $page = Record::query()->hasDistinctValues()->distinctSelectPaginate(['search' => $case['search']], $case['field'], 50);

        return ['values' => array_map(static fn (array $option) => scalar($option['value']), $page['data'])];
    }
    // The cursor endpoint: one page that holds every value, then whether a page of three can name
    // the next one, as serialising the response does.
    $GLOBALS['input'] = ['_dist' => $case['field'], '_fdist' => $case['search']];
    CursorPaginator::currentCursorResolver(static fn () => null);
    $page = Record::query()->hasDistinctValues()->paginate(100);
    $values = array_map('scalar', $page->items());
    try {
        Record::query()->hasDistinctValues()->paginate(3)->toArray();
        $next = true;
    } catch (\Exception) {
        $next = false;
    }
    $GLOBALS['input'] = [];

    return ['values' => $values, 'short_page_serialises' => $next];
}

/** Class and status only for foreign errors: their messages name files and the server. */
function failure(\Throwable $error): array
{
    $class = (new \ReflectionClass($error))->getShortName();
    $status = match (true) {
        method_exists($error, 'getStatusCode') => $error->getStatusCode(),
        default => 500,
    };
    $result = ['error' => $class, 'status' => $status];
    if ($status === 400) {
        $result['message'] = $error->getMessage();
    }

    return $result;
}

// --- run -------------------------------------------------------------------------------------------

$server = [
    'host' => getenv('QBC_DIFF_MYSQL_HOST') ?: '127.0.0.1',
    'port' => (int) (getenv('QBC_DIFF_MYSQL_PORT') ?: 33081),
    'user' => getenv('QBC_DIFF_MYSQL_USER') ?: 'root',
    'password' => getenv('QBC_DIFF_MYSQL_PASSWORD') ?: 'secret',
];
$database = 'qbc_diff_' . getmypid();
$admin = new PDO("mysql:host={$server['host']};port={$server['port']}", $server['user'], $server['password']);
$admin->setAttribute(PDO::ATTR_ERRMODE, PDO::ERRMODE_EXCEPTION);
$admin->exec("create database `$database` character set utf8mb4 collate utf8mb4_unicode_ci");

try {
    $capsule = new Capsule();
    $capsule->addConnection([
        'driver' => 'mysql',
        'host' => $server['host'],
        'port' => $server['port'],
        'database' => $database,
        'username' => $server['user'],
        'password' => $server['password'],
        'charset' => 'utf8mb4',
        'collation' => 'utf8mb4_unicode_ci',
    ]);
    $capsule->setAsGlobal();
    $capsule->bootEloquent();
    foreach (schema() as $statement) {
        Capsule::connection()->unprepared($statement);
    }
    Carbon::setTestNow(TODAY . ' 12:00:00');
    CarbonImmutable::setTestNow(TODAY . ' 12:00:00');

    $lines = [];
    foreach (cases() as $case) {
        useConfig($package, $case['config']);
        // As `bootHasQueryDefinition` does when the model boots.
        QueryBuilderRequest::setArrayValueDelimiter((string) config('query_builder_custom.has_query_definition.array_value_delimiter'));
        try {
            $result = answer($case);
        } catch (\Throwable $error) {
            $result = failure($error);
            $GLOBALS['input'] = [];
        }
        $lines[] = '    ' . json_encode($case + ['php' => $result], JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_THROW_ON_ERROR);
    }

    $header = [
        'reference' => [
            'package_commit' => getenv('QBC_PHP_COMMIT') ?: null,
            'php' => PHP_VERSION,
            'illuminate' => \Composer\InstalledVersions::getPrettyVersion('illuminate/database'),
            'query_builder' => \Composer\InstalledVersions::getPrettyVersion('spatie/laravel-query-builder'),
            'pagination' => getenv('QBC_PHP_PAGINATION_VERSION') ?: null,
            'mysql' => $admin->query('select version()')->fetchColumn(),
        ],
        'today' => TODAY,
        'configs' => variants(),
        'schema' => schema(),
    ];
    $json = rtrim(json_encode($header, JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_PRETTY_PRINT | JSON_THROW_ON_ERROR), "\n}");
    file_put_contents(__DIR__ . '/fixture.json', $json . ",\n    \"cases\": [\n" . implode(",\n", $lines) . "\n    ]\n}\n");
    fwrite(STDERR, count($lines) . " cases written\n");
} finally {
    $admin->exec("drop database `$database`");
}
