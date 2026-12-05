@0 = internal constant [4 x i8] c"0_t\00"
@1 = internal constant [6 x i8] c"1_t0a\00"
@2 = internal constant [8 x i8] c"2_t0a0r\00"
@3 = internal constant [8 x i8] c"3_t0a1r\00"
@4 = internal constant [6 x i8] c"4_t1r\00"
@array0 = internal constant [2 x ptr] [ptr inttoptr (i64 0 to ptr), ptr inttoptr (i64 1 to ptr)]
@array1 = internal constant [1 x ptr] [ptr inttoptr (i64 0 to ptr)]

define i64 @ENTRYPOINT__main() #0 {
block_0:
  %var_2 = alloca i64
  %var_9 = alloca i64
  %var_13 = alloca i1
  %var_16 = alloca i64
  %var_25 = alloca i64
  %var_34 = alloca i64
  %var_41 = alloca i64
  %var_50 = alloca i64
  %var_57 = alloca i64
  call void @__quantum__rt__initialize(ptr null)
  store i64 0, ptr %var_2
  br label %block_1
block_1:
  %var_3 = load i64, ptr %var_2
  %var_4 = icmp slt i64 %var_3, 2
  br i1 %var_4, label %block_2, label %block_3
block_2:
  %var_95 = load i64, ptr %var_2
  %var_96_offset_chk = icmp slt i64 %var_95, 0
  %var_96_offset = select i1 %var_96_offset_chk, i64 1, i64 0
  %var_96 = getelementptr [2 x ptr], ptr @array0, i64 %var_96_offset, i64 %var_95
  %var_5 = load ptr, ptr %var_96
  call void @H(ptr %var_5)
  %var_8 = add i64 %var_95, 1
  store i64 %var_8, ptr %var_2
  br label %block_1
block_3:
  store i64 0, ptr %var_9
  br label %block_4
block_4:
  %var_10 = load i64, ptr %var_9
  %var_11 = icmp sle i64 %var_10, 0
  store i1 true, ptr %var_13
  br i1 %var_11, label %block_5, label %block_6
block_5:
  %var_68 = load i1, ptr %var_13
  br i1 %var_68, label %block_7, label %block_8
block_6:
  store i1 false, ptr %var_13
  br label %block_5
block_7:
  call void @X(ptr inttoptr (i64 2 to ptr))
  call void @H(ptr inttoptr (i64 2 to ptr))
  store i64 0, ptr %var_16
  br label %block_9
block_8:
  call void @__quantum__qis__mresetz__body(ptr inttoptr (i64 0 to ptr), ptr inttoptr (i64 0 to ptr))
  call void @__quantum__qis__mresetz__body(ptr inttoptr (i64 1 to ptr), ptr inttoptr (i64 1 to ptr))
  call void @H(ptr inttoptr (i64 2 to ptr))
  call void @CNOT(ptr inttoptr (i64 2 to ptr), ptr inttoptr (i64 1 to ptr))
  call void @CNOT(ptr inttoptr (i64 2 to ptr), ptr inttoptr (i64 0 to ptr))
  call void @Rx(double -1.5707963267948966, ptr inttoptr (i64 1 to ptr))
  call void @Rz(double -1.5707963267948966, ptr inttoptr (i64 0 to ptr))
  call void @H(ptr inttoptr (i64 1 to ptr))
  call void @Rzz(double 1.5707963267948966, ptr inttoptr (i64 0 to ptr), ptr inttoptr (i64 1 to ptr))
  call void @H__Adj(ptr inttoptr (i64 1 to ptr))
  call void @CNOT__Adj(ptr inttoptr (i64 0 to ptr), ptr inttoptr (i64 1 to ptr))
  call void @CNOT__Adj(ptr inttoptr (i64 2 to ptr), ptr inttoptr (i64 0 to ptr))
  call void @CNOT__Adj(ptr inttoptr (i64 2 to ptr), ptr inttoptr (i64 1 to ptr))
  call void @H__Adj(ptr inttoptr (i64 2 to ptr))
  call void @__quantum__qis__m__body(ptr inttoptr (i64 1 to ptr), ptr inttoptr (i64 2 to ptr))
  call void @__quantum__rt__tuple_record_output(i64 2, ptr @0)
  call void @__quantum__rt__array_record_output(i64 2, ptr @1)
  call void @__quantum__rt__result_record_output(ptr inttoptr (i64 0 to ptr), ptr @2)
  call void @__quantum__rt__result_record_output(ptr inttoptr (i64 1 to ptr), ptr @3)
  call void @__quantum__rt__result_record_output(ptr inttoptr (i64 2 to ptr), ptr @4)
  ret i64 0
block_9:
  %var_17 = load i64, ptr %var_16
  %var_18 = icmp slt i64 %var_17, 1
  br i1 %var_18, label %block_10, label %block_11
block_10:
  %var_92 = load i64, ptr %var_16
  %var_93_offset_chk = icmp slt i64 %var_92, 0
  %var_93_offset = select i1 %var_93_offset_chk, i64 1, i64 0
  %var_93 = getelementptr [1 x ptr], ptr @array1, i64 %var_93_offset, i64 %var_92
  %var_19 = load ptr, ptr %var_93
  call void @X(ptr %var_19)
  %var_21 = add i64 %var_92, 1
  store i64 %var_21, ptr %var_16
  br label %block_9
block_11:
  call void @__quantum__qis__ccx__body(ptr inttoptr (i64 0 to ptr), ptr inttoptr (i64 1 to ptr), ptr inttoptr (i64 2 to ptr))
  store i64 0, ptr %var_25
  br label %block_12
block_12:
  %var_26 = load i64, ptr %var_25
  %var_27 = icmp sge i64 %var_26, 0
  br i1 %var_27, label %block_13, label %block_14
block_13:
  %var_28 = load i64, ptr %var_25
  %var_89_offset_chk = icmp slt i64 %var_28, 0
  %var_89_offset = select i1 %var_89_offset_chk, i64 1, i64 0
  %var_89 = getelementptr [1 x ptr], ptr @array1, i64 %var_89_offset, i64 %var_28
  %var_29 = load ptr, ptr %var_89
  call void @X__Adj(ptr %var_29)
  %var_90 = load i64, ptr %var_25
  %var_32 = add i64 %var_90, -1
  store i64 %var_32, ptr %var_25
  br label %block_12
block_14:
  call void @H__Adj(ptr inttoptr (i64 2 to ptr))
  call void @X__Adj(ptr inttoptr (i64 2 to ptr))
  store i64 1, ptr %var_34
  br label %block_15
block_15:
  %var_35 = load i64, ptr %var_34
  %var_36 = icmp sge i64 %var_35, 0
  br i1 %var_36, label %block_16, label %block_17
block_16:
  %var_37 = load i64, ptr %var_34
  %var_86_offset_chk = icmp slt i64 %var_37, 0
  %var_86_offset = select i1 %var_86_offset_chk, i64 1, i64 0
  %var_86 = getelementptr [2 x ptr], ptr @array0, i64 %var_86_offset, i64 %var_37
  %var_38 = load ptr, ptr %var_86
  call void @H__Adj(ptr %var_38)
  %var_87 = load i64, ptr %var_34
  %var_40 = add i64 %var_87, -1
  store i64 %var_40, ptr %var_34
  br label %block_15
block_17:
  store i64 0, ptr %var_41
  br label %block_18
block_18:
  %var_42 = load i64, ptr %var_41
  %var_43 = icmp slt i64 %var_42, 2
  br i1 %var_43, label %block_19, label %block_20
block_19:
  %var_83 = load i64, ptr %var_41
  %var_84_offset_chk = icmp slt i64 %var_83, 0
  %var_84_offset = select i1 %var_84_offset_chk, i64 1, i64 0
  %var_84 = getelementptr [2 x ptr], ptr @array0, i64 %var_84_offset, i64 %var_83
  %var_44 = load ptr, ptr %var_84
  call void @X(ptr %var_44)
  %var_46 = add i64 %var_83, 1
  store i64 %var_46, ptr %var_41
  br label %block_18
block_20:
  call void @__quantum__qis__cz__body(ptr inttoptr (i64 0 to ptr), ptr inttoptr (i64 1 to ptr))
  store i64 1, ptr %var_50
  br label %block_21
block_21:
  %var_51 = load i64, ptr %var_50
  %var_52 = icmp sge i64 %var_51, 0
  br i1 %var_52, label %block_22, label %block_23
block_22:
  %var_53 = load i64, ptr %var_50
  %var_80_offset_chk = icmp slt i64 %var_53, 0
  %var_80_offset = select i1 %var_80_offset_chk, i64 1, i64 0
  %var_80 = getelementptr [2 x ptr], ptr @array0, i64 %var_80_offset, i64 %var_53
  %var_54 = load ptr, ptr %var_80
  call void @X__Adj(ptr %var_54)
  %var_81 = load i64, ptr %var_50
  %var_56 = add i64 %var_81, -1
  store i64 %var_56, ptr %var_50
  br label %block_21
block_23:
  store i64 0, ptr %var_57
  br label %block_24
block_24:
  %var_58 = load i64, ptr %var_57
  %var_59 = icmp slt i64 %var_58, 2
  br i1 %var_59, label %block_25, label %block_26
block_25:
  %var_77 = load i64, ptr %var_57
  %var_78_offset_chk = icmp slt i64 %var_77, 0
  %var_78_offset = select i1 %var_78_offset_chk, i64 1, i64 0
  %var_78 = getelementptr [2 x ptr], ptr @array0, i64 %var_78_offset, i64 %var_77
  %var_60 = load ptr, ptr %var_78
  call void @H(ptr %var_60)
  %var_62 = add i64 %var_77, 1
  store i64 %var_62, ptr %var_57
  br label %block_24
block_26:
  %var_75 = load i64, ptr %var_9
  %var_63 = add i64 %var_75, 1
  store i64 %var_63, ptr %var_9
  br label %block_4
}

declare void @__quantum__rt__initialize(ptr)

define internal void @H(ptr %var_7) {
block_27:
  call void @__quantum__qis__h__body(ptr %var_7)
  ret void
}

declare void @__quantum__qis__h__body(ptr)

define internal void @X(ptr %var_15) {
block_28:
  call void @__quantum__qis__x__body(ptr %var_15)
  ret void
}

declare void @__quantum__qis__x__body(ptr)

declare void @__quantum__qis__ccx__body(ptr, ptr, ptr)

define internal void @X__Adj(ptr %var_31) {
block_29:
  call void @__quantum__qis__x__body(ptr %var_31)
  ret void
}

define internal void @H__Adj(ptr %var_33) {
block_30:
  call void @__quantum__qis__h__body(ptr %var_33)
  ret void
}

declare void @__quantum__qis__cz__body(ptr, ptr)

declare void @__quantum__qis__mresetz__body(ptr, ptr) #1

define internal void @CNOT(ptr %var_67, ptr %var_68) {
block_31:
  call void @__quantum__qis__cx__body(ptr %var_67, ptr %var_68)
  ret void
}

declare void @__quantum__qis__cx__body(ptr, ptr)

define internal void @Rx(double %var_71, ptr %var_72) {
block_32:
  call void @__quantum__qis__rx__body(double %var_71, ptr %var_72)
  ret void
}

declare void @__quantum__qis__rx__body(double, ptr)

define internal void @Rz(double %var_75, ptr %var_76) {
block_33:
  call void @__quantum__qis__rz__body(double %var_75, ptr %var_76)
  ret void
}

declare void @__quantum__qis__rz__body(double, ptr)

define internal void @Rzz(double %var_79, ptr %var_80, ptr %var_81) {
block_34:
  call void @__quantum__qis__rzz__body(double %var_79, ptr %var_80, ptr %var_81)
  ret void
}

declare void @__quantum__qis__rzz__body(double, ptr, ptr)

define internal void @CNOT__Adj(ptr %var_85, ptr %var_86) {
block_35:
  call void @__quantum__qis__cx__body(ptr %var_85, ptr %var_86)
  ret void
}

declare void @__quantum__qis__m__body(ptr, ptr) #1

declare void @__quantum__rt__tuple_record_output(i64, ptr)

declare void @__quantum__rt__array_record_output(i64, ptr)

declare void @__quantum__rt__result_record_output(ptr, ptr)

attributes #0 = { "entry_point" "output_labeling_schema" "qir_profiles"="adaptive_profile" "required_num_qubits"="3" "required_num_results"="3" }
attributes #1 = { "irreversible" }
attributes #2 = { nofree nosync nounwind willreturn memory(argmem: read) }

; module flags

!llvm.module.flags = !{!0, !1, !2, !3, !4, !5, !6, !7, !8, !9}

!0 = !{i32 1, !"qir_major_version", i32 2}
!1 = !{i32 7, !"qir_minor_version", i32 1}
!2 = !{i32 1, !"dynamic_qubit_management", i1 false}
!3 = !{i32 1, !"dynamic_result_management", i1 false}
!4 = !{i32 5, !"int_computations", !{!"i64"}}
!5 = !{i32 5, !"float_computations", !{!"double"}}
!6 = !{i32 7, !"backwards_branching", i2 3}
!7 = !{i32 1, !"arrays", i1 true}
!8 = !{i32 1, !"ir_functions", i1 true}
!9 = !{i32 1, !"writable_results", i1 true}
