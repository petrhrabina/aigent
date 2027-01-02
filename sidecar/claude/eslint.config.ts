import phcs from '@ph/phcs';

export default [...phcs(), { name: 'null zůstává na hranici: v odpovědích JSON-RPC a ve zprávách SDK', files: ['src/{rpc,session,testing}.ts'], rules: { 'phcs/no-null': 'off' } }];
